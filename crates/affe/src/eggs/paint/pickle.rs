//! A reader for the Python pickles inside old `.paint` files, purpose-built and safe.
//!
//! The old editor saved the board with `pickle.dump(board, file)` (inside a bzip2 stream), where
//! the board is a `list` of rows (each a `list`) of `module3.Cell` objects whose `__dict__` is
//! `{'color': '#333', 'char': ''}` (both `str`). This module understands exactly the subset of
//! the pickle protocols 2 to 5 that such files use, and nothing else.
//!
//! # Why not `serde-pickle`
//!
//! `serde-pickle` parses these files, but it turns `Cell` instances into plain dictionaries and
//! discards the class, so a file that instantiates *any* other class would be accepted. A paint
//! file may come from anywhere, so this reader keeps the class: only the two globals of
//! `module3` (`Cell`, and the enum `Color` which pickles as a call with the colour value) are
//! accepted and every other global, opcode or object shape is an error.
//!
//! # Safety properties
//!
//! - Nothing is ever executed or instantiated: a "global" is only a name that is checked against
//!   the allow-list, `REDUCE`/`NEWOBJ`/`BUILD` only build [`Obj`] records.
//! - All containers live in an arena addressed by index, so no deeply nested input can overflow
//!   the stack when it is dropped, and the document is extracted without recursion.
//! - Every length is checked against the data that is left, and the work is proportional to the
//!   input size (the caller bounds the input size).

use std::collections::HashMap;
use std::rc::Rc;

use super::model::{Cell, Color, EMPTY_GLYPH, MAX_CELLS, PaintDocument};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Class {
    Cell,
    Color,
}

#[derive(Clone, Debug)]
enum Value {
    None,
    Bool(#[allow(dead_code)] bool),
    Int(#[allow(dead_code)] i64),
    Str(Rc<str>),
    Obj(usize),
    Class(Class),
}

#[derive(Debug)]
enum Obj {
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    /// A `Cell` instance; the fields are set by `BUILD`.
    Cell {
        color: Option<Rc<str>>,
        char: Option<Rc<str>>,
    },
}

/// The modules whose `Cell` and `Color` are accepted: the module of the old editor
/// (`util.super_important_modules.module3`) and the shorter spellings of the same file.
fn is_module3(module: &str) -> bool {
    matches!(
        module,
        "util.super_important_modules.module3" | "super_important_modules.module3" | "module3"
    )
}

fn resolve_global(module: &str, name: &str) -> Result<Class, String> {
    match (is_module3(module), name) {
        (true, "Cell") => Ok(Class::Cell),
        (true, "Color") => Ok(Class::Color),
        _ => Err(format!(
            "the file refers to the class `{module}.{name}`, which a paint file never contains"
        )),
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    stack: Vec<Value>,
    marks: Vec<usize>,
    memo: HashMap<u64, Value>,
    next_memo: u64,
    heap: Vec<Obj>,
}

const TRUNCATED: &str = "the pickle data ends unexpectedly";

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&end| end <= self.data.len());
        let end = end.ok_or(TRUNCATED)?;
        let bytes = &self.data[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().expect("2 bytes"),
        ))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("4 bytes"),
        ))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("8 bytes"),
        ))
    }

    fn line(&mut self) -> Result<&'a str, String> {
        let rest = &self.data[self.pos..];
        let len = rest.iter().position(|&b| b == b'\n').ok_or(TRUNCATED)?;
        let line = std::str::from_utf8(&rest[..len])
            .map_err(|_| "a name in the pickle is not valid UTF-8".to_owned())?;
        self.pos += len + 1;
        Ok(line)
    }

    fn string(&mut self, len: u64) -> Result<Value, String> {
        let len = usize::try_from(len).map_err(|_| TRUNCATED.to_owned())?;
        let bytes = self.take(len)?;
        let text = std::str::from_utf8(bytes)
            .map_err(|_| "a string in the pickle is not valid UTF-8".to_owned())?;
        Ok(Value::Str(Rc::from(text)))
    }

    fn pop(&mut self) -> Result<Value, String> {
        self.stack
            .pop()
            .ok_or_else(|| "the pickle pops from an empty stack".to_owned())
    }

    fn top(&self) -> Result<&Value, String> {
        self.stack
            .last()
            .ok_or_else(|| "the pickle reads from an empty stack".to_owned())
    }

    /// The values above the most recent `MARK`.
    fn pop_mark(&mut self) -> Result<Vec<Value>, String> {
        let mark = self
            .marks
            .pop()
            .ok_or_else(|| "the pickle uses a MARK that was never set".to_owned())?;
        if mark > self.stack.len() {
            return Err("the pickle pops below a MARK".to_owned());
        }
        Ok(self.stack.split_off(mark))
    }

    fn alloc(&mut self, obj: Obj) -> Value {
        self.heap.push(obj);
        Value::Obj(self.heap.len() - 1)
    }

    fn memo_get(&self, index: u64) -> Result<Value, String> {
        self.memo
            .get(&index)
            .cloned()
            .ok_or_else(|| "the pickle reads a memo slot that was never written".to_owned())
    }

    fn list_of_top(&mut self) -> Result<usize, String> {
        match self.top()? {
            Value::Obj(i) if matches!(self.heap[*i], Obj::List(_)) => Ok(*i),
            _ => Err("the pickle appends to something that is not a list".to_owned()),
        }
    }

    fn dict_of_top(&mut self) -> Result<usize, String> {
        match self.top()? {
            Value::Obj(i) if matches!(self.heap[*i], Obj::Dict(_)) => Ok(*i),
            _ => Err("the pickle sets an item of something that is not a dict".to_owned()),
        }
    }

    fn tuple_items(&self, value: &Value) -> Result<&[Value], String> {
        match value {
            Value::Obj(i) => match &self.heap[*i] {
                Obj::Tuple(items) => Ok(items),
                _ => Err("the pickle passes arguments that are not a tuple".to_owned()),
            },
            _ => Err("the pickle passes arguments that are not a tuple".to_owned()),
        }
    }

    fn make_tuple(&mut self, n: usize) -> Result<(), String> {
        if self.stack.len() < n {
            return Err("the pickle pops from an empty stack".to_owned());
        }
        let items = self.stack.split_off(self.stack.len() - n);
        let tuple = self.alloc(Obj::Tuple(items));
        self.stack.push(tuple);
        Ok(())
    }

    fn run(&mut self) -> Result<Value, String> {
        loop {
            let op = self.byte()?;
            match op {
                0x80 => {
                    // PROTO
                    let version = self.byte()?;
                    if !(2..=5).contains(&version) {
                        return Err(format!("unsupported pickle protocol {version}"));
                    }
                }
                0x95 => {
                    self.take(8)?; // FRAME: the length only helps buffering
                }
                b'.' => return self.pop(), // STOP
                b'(' => self.marks.push(self.stack.len()),
                b'N' => self.stack.push(Value::None),
                0x88 => self.stack.push(Value::Bool(true)),
                0x89 => self.stack.push(Value::Bool(false)),
                b'K' => {
                    let n = self.byte()?;
                    self.stack.push(Value::Int(i64::from(n)));
                }
                b'M' => {
                    let n = self.u16()?;
                    self.stack.push(Value::Int(i64::from(n)));
                }
                b'J' => {
                    let n = self.u32()? as i32;
                    self.stack.push(Value::Int(i64::from(n)));
                }
                b']' => {
                    let list = self.alloc(Obj::List(Vec::new()));
                    self.stack.push(list);
                }
                b'}' => {
                    let dict = self.alloc(Obj::Dict(Vec::new()));
                    self.stack.push(dict);
                }
                b')' => {
                    let tuple = self.alloc(Obj::Tuple(Vec::new()));
                    self.stack.push(tuple);
                }
                b'l' => {
                    let items = self.pop_mark()?;
                    let list = self.alloc(Obj::List(items));
                    self.stack.push(list);
                }
                b'a' => {
                    let item = self.pop()?;
                    let list = self.list_of_top()?;
                    if let Obj::List(items) = &mut self.heap[list] {
                        items.push(item);
                    }
                }
                b'e' => {
                    let new_items = self.pop_mark()?;
                    let list = self.list_of_top()?;
                    if let Obj::List(items) = &mut self.heap[list] {
                        items.extend(new_items);
                    }
                }
                b's' => {
                    let value = self.pop()?;
                    let key = self.pop()?;
                    let dict = self.dict_of_top()?;
                    if let Obj::Dict(entries) = &mut self.heap[dict] {
                        entries.push((key, value));
                    }
                }
                b'u' => {
                    let flat = self.pop_mark()?;
                    if flat.len() % 2 != 0 {
                        return Err("the pickle sets a dict item without a value".to_owned());
                    }
                    let dict = self.dict_of_top()?;
                    if let Obj::Dict(entries) = &mut self.heap[dict] {
                        let mut it = flat.into_iter();
                        while let (Some(key), Some(value)) = (it.next(), it.next()) {
                            entries.push((key, value));
                        }
                    }
                }
                b't' => {
                    let items = self.pop_mark()?;
                    let tuple = self.alloc(Obj::Tuple(items));
                    self.stack.push(tuple);
                }
                0x85 => self.make_tuple(1)?,
                0x86 => self.make_tuple(2)?,
                0x87 => self.make_tuple(3)?,
                b'X' => {
                    let len = u64::from(self.u32()?);
                    let value = self.string(len)?;
                    self.stack.push(value);
                }
                0x8c => {
                    let len = u64::from(self.byte()?);
                    let value = self.string(len)?;
                    self.stack.push(value);
                }
                0x8d => {
                    let len = self.u64()?;
                    let value = self.string(len)?;
                    self.stack.push(value);
                }
                0x94 => {
                    let value = self.top()?.clone();
                    self.memo.insert(self.next_memo, value);
                    self.next_memo += 1;
                }
                b'q' => {
                    let index = u64::from(self.byte()?);
                    let value = self.top()?.clone();
                    self.memo.insert(index, value);
                }
                b'r' => {
                    let index = u64::from(self.u32()?);
                    let value = self.top()?.clone();
                    self.memo.insert(index, value);
                }
                b'h' => {
                    let index = u64::from(self.byte()?);
                    let value = self.memo_get(index)?;
                    self.stack.push(value);
                }
                b'j' => {
                    let index = u64::from(self.u32()?);
                    let value = self.memo_get(index)?;
                    self.stack.push(value);
                }
                b'c' => {
                    let module = self.line()?.to_owned();
                    let name = self.line()?.to_owned();
                    self.stack
                        .push(Value::Class(resolve_global(&module, &name)?));
                }
                0x93 => {
                    let name = self.pop()?;
                    let module = self.pop()?;
                    match (module, name) {
                        (Value::Str(module), Value::Str(name)) => {
                            self.stack
                                .push(Value::Class(resolve_global(&module, &name)?));
                        }
                        _ => return Err("the pickle names a class with non-strings".to_owned()),
                    }
                }
                0x81 => {
                    // NEWOBJ: `cls.__new__(cls, *args)`
                    let args = self.pop()?;
                    let class = self.pop()?;
                    if !self.tuple_items(&args)?.is_empty() {
                        return Err("the pickle creates an object with arguments".to_owned());
                    }
                    match class {
                        Value::Class(Class::Cell) => {
                            let cell = self.alloc(Obj::Cell {
                                color: None,
                                char: None,
                            });
                            self.stack.push(cell);
                        }
                        _ => return Err("the pickle creates an object that is no Cell".to_owned()),
                    }
                }
                b'R' => {
                    // REDUCE: only the enum `Color('#333')` (an enum pickles as its value call)
                    let args = self.pop()?;
                    let class = self.pop()?;
                    let items = self.tuple_items(&args)?;
                    match (class, items) {
                        (Value::Class(Class::Color), [Value::Str(value)]) => {
                            if Color::from_hex(value).is_none() {
                                return Err(format!("`{value}` is not a colour of the palette"));
                            }
                            let value = Value::Str(value.clone());
                            self.stack.push(value);
                        }
                        _ => return Err("the pickle calls something that is no Color".to_owned()),
                    }
                }
                b'b' => {
                    // BUILD: `obj.__dict__.update(state)`
                    let state = self.pop()?;
                    let target = match self.top()? {
                        Value::Obj(i) if matches!(self.heap[*i], Obj::Cell { .. }) => *i,
                        _ => return Err("the pickle builds an object that is no Cell".to_owned()),
                    };
                    let (color, ch) = self.cell_state(&state)?;
                    self.heap[target] = Obj::Cell {
                        color: Some(color),
                        char: Some(ch),
                    };
                }
                b'0' => {
                    self.pop()?; // POP
                }
                other => {
                    return Err(format!(
                        "unsupported pickle opcode 0x{other:02x} at byte {}",
                        self.pos - 1
                    ));
                }
            }
        }
    }

    /// The `color` and `char` strings of the state dict of a `Cell`. Other attributes are ignored.
    fn cell_state(&self, state: &Value) -> Result<(Rc<str>, Rc<str>), String> {
        let entries = match state {
            Value::Obj(i) => match &self.heap[*i] {
                Obj::Dict(entries) => entries,
                _ => return Err("the state of a Cell is not a dict".to_owned()),
            },
            _ => return Err("the state of a Cell is not a dict".to_owned()),
        };
        let find = |name: &str| {
            entries
                .iter()
                .rev()
                .find_map(|(key, value)| match (key, value) {
                    (Value::Str(key), Value::Str(value)) if &**key == name => Some(value.clone()),
                    _ => None,
                })
        };
        match (find("color"), find("char")) {
            (Some(color), Some(ch)) => Ok((color, ch)),
            _ => Err("a Cell lacks a `color` or `char` string".to_owned()),
        }
    }

    /// Turns the unpickled `list[list[Cell]]` into a document.
    fn into_document(self, value: Value) -> Result<PaintDocument, String> {
        let rows = self.list_items(&value, "the board")?;
        let height = u16::try_from(rows.len())
            .ok()
            .filter(|&h| h > 0)
            .ok_or_else(|| format!("the board has {} rows", rows.len()))?;
        let first = self.list_items(&rows[0], "a row of the board")?;
        let width = u16::try_from(first.len())
            .ok()
            .filter(|&w| w > 0)
            .ok_or_else(|| format!("the board has rows of {} cells", first.len()))?;
        if usize::from(width) * usize::from(height) > MAX_CELLS {
            return Err(format!("the board is too large ({width} x {height} cells)"));
        }
        let mut cells = Vec::with_capacity(usize::from(width) * usize::from(height));
        for (y, row) in rows.iter().enumerate() {
            let row = self.list_items(row, "a row of the board")?;
            if row.len() != usize::from(width) {
                return Err(format!(
                    "row {} has {} cells, but the first row has {width}",
                    y + 1,
                    row.len()
                ));
            }
            for cell in row {
                cells.push(self.cell(cell)?);
            }
        }
        PaintDocument::from_cells(width, height, cells)
            .ok_or_else(|| "the board is not a valid canvas".to_owned())
    }

    fn list_items(&self, value: &Value, what: &str) -> Result<&[Value], String> {
        match value {
            Value::Obj(i) => match &self.heap[*i] {
                Obj::List(items) => Ok(items),
                _ => Err(format!("{what} is not a list")),
            },
            _ => Err(format!("{what} is not a list")),
        }
    }

    fn cell(&self, value: &Value) -> Result<Cell, String> {
        let Value::Obj(i) = value else {
            return Err("a cell of the board is not a Cell".to_owned());
        };
        let Obj::Cell {
            color: Some(color),
            char: Some(ch),
        } = &self.heap[*i]
        else {
            return Err("a cell of the board is not a complete Cell".to_owned());
        };
        let color = Color::from_hex(color)
            .ok_or_else(|| format!("`{color}` is not a colour of the palette"))?;
        // A Cell holds at most one character; take the first one of anything longer.
        let glyph = ch.chars().next().unwrap_or(EMPTY_GLYPH);
        Ok(Cell { color, glyph })
    }
}

/// Reads the board out of a pickle (the decompressed content of a legacy `.paint` file).
/// Anything but a rectangular `list[list[Cell]]` of known colours is an error with a
/// description of what is wrong.
pub fn read_board(data: &[u8]) -> Result<PaintDocument, String> {
    let mut reader = Reader {
        data,
        pos: 0,
        stack: Vec::new(),
        marks: Vec::new(),
        memo: HashMap::new(),
        next_memo: 0,
        heap: Vec::new(),
    };
    let value = reader.run()?;
    reader.into_document(value)
}
