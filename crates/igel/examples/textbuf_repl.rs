//! A line-oriented REPL for exercising [`igel::TextBuffer`]: inserts, deletes, movement,
//! selection, and undo/redo. Commands are read from stdin, so it can be scripted.
//!
//! Run with `cargo run -p igel --example textbuf_repl`, then type `help`. For example:
//!
//! ```text
//! printf 'type hello\ntype  world\nleft 5\ninsert big \nundo\nundo\nredo\nshow\n' |
//!     cargo run -p igel --example textbuf_repl
//! ```

use std::io::{self, BufRead, IsTerminal, Write};

use igel::TextBuffer;

const HELP: &str = "\
commands (text arguments understand \\n, \\t and \\\\):
  type <text>      type each char (consecutive typing is one undo step)
  insert <text>    insert at the cursor (its own undo step, like paste)
  bs [n]           delete n graphemes backward (default 1)
  del [n]          delete n graphemes forward (default 1)
  left|right|up|down [n]   move by graphemes / lines
  home|end         start / end of line
  top|bottom       start / end of document
  goto <idx>       set the cursor to a char index (snaps to a grapheme boundary)
  sel              start a selection at the cursor
  unsel            clear the selection
  all              select all
  replace <text>   replace the selection (or insert) with text
  cut              delete the selection
  undo|redo        undo / redo one step
  break            end the current typing run
  log              show the edit log
  show             show the buffer
  help|quit";

fn main() {
    let interactive = io::stdin().is_terminal();
    let mut buf = TextBuffer::new("");
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    if interactive {
        let _ = writeln!(out, "igel TextBuffer REPL; type `help`.");
    }
    prompt(&mut out, interactive);
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if !interactive {
            let _ = writeln!(out, "> {line}");
        }
        let (cmd, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        // Only `type`/`insert`/`replace` take text verbatim (leading spaces after the first one
        // are part of it); everything else treats `rest` as an argument.
        let n = rest.trim().parse::<usize>().unwrap_or(1);
        let before = buf.revision();
        let outcome = match cmd {
            "" => None,
            "quit" | "exit" => break,
            "help" => {
                let _ = writeln!(out, "{HELP}");
                None
            }
            "type" => Some(unescape(rest).chars().all(|c| buf.type_char(c))),
            "insert" => Some(buf.insert(&unescape(rest))),
            "replace" => Some(buf.replace_selection(&unescape(rest))),
            "bs" => Some(buf.delete_backward(n)),
            "del" => Some(buf.delete_forward(n)),
            "cut" => Some(buf.delete_selection()),
            "left" => Some((0..n).all(|_| buf.move_left())),
            "right" => Some((0..n).all(|_| buf.move_right())),
            "up" => Some(buf.move_up(n)),
            "down" => Some(buf.move_down(n)),
            "home" => {
                buf.move_line_start();
                None
            }
            "end" => {
                buf.move_line_end();
                None
            }
            "top" => {
                buf.move_doc_start();
                None
            }
            "bottom" => {
                buf.move_doc_end();
                None
            }
            "goto" => {
                buf.set_cursor(rest.trim().parse().unwrap_or(0));
                None
            }
            "sel" => {
                buf.start_selection();
                None
            }
            "unsel" => {
                buf.clear_selection();
                None
            }
            "all" => {
                buf.select_all();
                None
            }
            "undo" => Some(buf.undo()),
            "redo" => Some(buf.redo()),
            "break" => {
                buf.break_undo_group();
                None
            }
            "log" => {
                match buf.edits_since(0) {
                    Ok(edits) => {
                        for e in edits {
                            let _ = writeln!(out, "  {e:?}");
                        }
                    }
                    Err(e) => {
                        let _ = writeln!(out, "  {e}");
                    }
                }
                None
            }
            "show" => None,
            other => {
                let _ = writeln!(out, "unknown command {other:?}; try `help`");
                None
            }
        };
        if outcome == Some(false) {
            let _ = writeln!(out, "  (nothing happened)");
        }
        show(&mut out, &buf, buf.revision() != before);
        prompt(&mut out, interactive);
    }
}

fn prompt(out: &mut impl Write, interactive: bool) {
    if interactive {
        let _ = write!(out, "> ");
        let _ = out.flush();
    }
}

/// Prints the document with `|` at the cursor and `[..]` around the selection, plus a status line.
fn show(out: &mut impl Write, buf: &TextBuffer, changed: bool) {
    let text = buf.text();
    let chars: Vec<char> = text.chars().collect();
    let sel = buf.selection_range();
    let mut rendered = String::new();
    for i in 0..=chars.len() {
        if sel.as_ref().is_some_and(|r| r.start == i) {
            rendered.push('[');
        }
        if buf.cursor() == i {
            rendered.push('|');
        }
        if sel.as_ref().is_some_and(|r| r.end == i) {
            rendered.push(']');
        }
        if let Some(&c) = chars.get(i) {
            match c {
                '\n' => rendered.push_str("\\n\n"),
                '\t' => rendered.push_str("\\t"),
                c => rendered.push(c),
            }
        }
    }
    let (line, col) = buf.cursor_line_col();
    let _ = writeln!(out, "{rendered}");
    let _ = writeln!(
        out,
        "  [rev {}{} | cursor {} (line {line}, col {col}) | undo {} redo {}]",
        buf.revision(),
        if changed { "*" } else { "" },
        buf.cursor(),
        buf.undo_depth(),
        buf.redo_depth(),
    );
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}
