//! Tests of the incremental engine: spans against syntect directly, checkpoints and early stop,
//! multi-line constructs, line deltas, the long-line cutoff, approximation, and the property that
//! incremental highlighting equals highlighting from scratch.

use std::ops::Range;

use igel::{Rope, Style, TextBuffer};
use proptest::prelude::*;
use syntect::easy::HighlightLines;

use super::*;
use crate::highlight::assets::{syntaxes, theme};
use crate::highlight::mapping::select_syntax_for_text;

/// `(char range, style, is_comment)` of one span, with the style resolved.
type Resolved = (Range<usize>, Style, bool);

/// The checkpoint interval, as a count of parsed lines.
const CP: u64 = CHECKPOINT_INTERVAL as u64;

fn syntax_for(path: &str) -> &'static SyntaxReference {
    select_syntax_for_text(syntaxes(), path, "")
}

fn engine(path: &str, text: &str) -> Engine {
    Engine::new(syntaxes(), theme(), syntax_for(path), Rope::from_str(text))
}

fn resolve(engine: &mut Engine, lines: &[LineSpans]) -> Vec<Vec<Resolved>> {
    let styles = engine.styles();
    lines
        .iter()
        .map(|spans| {
            spans
                .iter()
                .map(|s| (s.range(), styles[usize::from(s.style)], s.is_comment))
                .collect()
        })
        .collect()
}

/// The spans of the whole text from scratch, by a fresh engine.
fn from_scratch(path: &str, rope: &Rope) -> Vec<Vec<Resolved>> {
    let mut fresh = Engine::new(syntaxes(), theme(), syntax_for(path), rope.clone());
    let result = fresh.highlight_range(0, fresh.line_count());
    assert!(result.exact);
    resolve(&mut fresh, &result.lines)
}

/// Runs the background pass to the end.
fn catch_up(engine: &mut Engine) {
    while engine.step(Budget::lines(50)) {}
    assert!(!engine.has_pending());
}

/// Every line of the document, requested one by one with an empty cache, so that each result
/// is derived from a checkpoint.
fn via_checkpoints(engine: &mut Engine) -> Vec<Vec<Resolved>> {
    let mut all = Vec::new();
    for line in 0..engine.line_count() {
        engine.cache.clear();
        let result = engine.highlight_range(line, line + 1);
        assert!(
            result.exact,
            "line {line} should be exact after catching up"
        );
        all.extend(resolve(engine, &result.lines));
    }
    all
}

/// `s` without the hexadecimal numbers (pointers) in it.
fn without_pointers(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find("0x") {
        out.push_str(&rest[..at]);
        rest = rest[at + 2..].trim_start_matches(|c: char| c.is_ascii_hexdigit());
    }
    out + rest
}

/// Whether two states are the same. `==` is too strict for states that hold a regex capture
/// (inside a Python docstring, a Markdown fence, a heredoc): the oniguruma `Region` in them
/// compares raw pointers, so such a state differs from its own clone. The engine only ever
/// *misses* an early stop because of this, which is safe; the test compares the `Debug` output
/// without the pointers instead.
fn same_state(a: &States, b: &States) -> bool {
    a == b
        || without_pointers(&format!("{:?}", (&a.parse, &a.highlight)))
            == without_pointers(&format!("{:?}", (&b.parse, &b.highlight)))
}

/// Asserts that every checkpoint holds the state a sequential parse from the start has there.
fn assert_checkpoints_are_exact(engine: &mut Engine) {
    let mut states = engine.initial_states();
    let mut next = 0;
    for line in 0..engine.line_count() {
        while next < engine.checkpoints.len() && engine.checkpoints[next].line < line {
            next += 1; // a checkpoint on a line that does not exist: caught below
        }
        if let Some(cp) = engine.checkpoints.get(next)
            && cp.line == line
        {
            assert!(
                same_state(&cp.states, &states),
                "checkpoint at line {line} is wrong"
            );
        }
        engine.lh.line(&engine.rope, line, &mut states, false);
    }
    assert!(
        engine
            .checkpoints
            .iter()
            .all(|c| c.line < engine.line_count())
    );
}

/// What syntect's own `HighlightLines` gives: char ranges per line with the converted style,
/// adjacent equal styles merged, line breaks excluded.
fn oracle(path: &str, text: &str) -> Vec<Vec<(Range<usize>, Style)>> {
    let mut hl = HighlightLines::new(syntax_for(path), theme());
    let mut lines = Vec::new();
    for line in text.split_inclusive('\n') {
        let mut out: Vec<(Range<usize>, Style)> = Vec::new();
        let mut pos = 0;
        for (style, piece) in hl.highlight_line(line, syntaxes()).unwrap() {
            let piece = piece.strip_suffix('\n').unwrap_or(piece);
            if piece.is_empty() {
                continue;
            }
            let end = pos + piece.chars().count();
            let style = to_igel_style(style);
            match out.last_mut() {
                Some((range, last)) if *last == style => range.end = end,
                _ => out.push((pos..end, style)),
            }
            pos = end;
        }
        lines.push(out);
    }
    lines
}

fn python_text(lines: usize) -> String {
    let mut text = String::new();
    for i in 0..lines / 4 {
        text.push_str(&format!(
            "def func_{i}(a, b):\n    # compute {i}\n    s = \"value {i}\" + str(a)\n    return s\n"
        ));
    }
    text
}

/// A buffer plus the edits made to it since the engine last saw it.
struct Doc {
    buffer: TextBuffer,
    seen: u64,
}

impl Doc {
    fn new(text: &str) -> Doc {
        Doc {
            buffer: TextBuffer::new(text),
            seen: 0,
        }
    }

    fn edit(&mut self, range: Range<usize>, text: &str) {
        self.buffer.replace_range(range, text);
    }

    fn sync(&mut self, engine: &mut Engine) {
        let edits = self.buffer.edits_since(self.seen).ok();
        engine.update(self.buffer.rope().clone(), edits.as_deref());
        self.seen = self.buffer.revision();
    }
}

#[test]
fn engine_agrees_with_syntect_for_a_python_snippet() {
    let text = "#!/usr/bin/env python\n\
                import os  # comment\n\
                class A(object):\n\
                \x20   \"\"\"Doc\n\
                    string \u{e9}\u{4e2d}\"\"\"\n\
                \x20   def f(self, x=1):\n\
                \x20       return f\"{x}\" + 'é'\n\
                \n\
                x = [1, 2.5, None]";
    let mut e = engine("a.py", text);
    let result = e.highlight_range(0, 100);
    assert!(result.exact);
    assert_eq!(result.lines.len(), 9);
    let ours = resolve(&mut e, &result.lines);
    let expected = oracle("a.py", text);
    for (i, (ours, expected)) in ours.iter().zip(&expected).enumerate() {
        let ours: Vec<_> = ours.iter().map(|(r, s, _)| (r.clone(), *s)).collect();
        assert_eq!(&ours, expected, "line {i}");
    }
}

#[test]
fn spans_are_coloured_and_flag_comments() {
    let mut e = engine("a.py", "x = 1  # note\ns = \"doc\"\ndef f(): pass\n");
    let result = e.highlight_range(0, 3);
    let lines = resolve(&mut e, &result.lines);
    // `# note` is a comment, nothing else is.
    let comment: Vec<_> = lines[0].iter().filter(|s| s.2).collect();
    assert_eq!(comment.len(), 1);
    assert_eq!(comment[0].0, 7..13);
    assert!(lines[0].iter().filter(|s| !s.2).all(|s| s.0.end <= 7));
    // A string is not a comment (a docstring would be: Sublime's Python scopes it
    // `comment.block.documentation`).
    assert!(lines[1].iter().all(|s| !s.2));
    // Foreground colours only.
    assert!(
        lines
            .iter()
            .flatten()
            .all(|s| s.1.fg.is_some() && s.1.bg.is_none())
    );
    // The `def` keyword and the function name are coloured differently.
    let def = lines[2].iter().find(|s| s.0.start == 0).unwrap();
    let name = lines[2].iter().find(|s| s.0.contains(&4)).unwrap();
    assert_ne!(def.1, name.1);
    // Spans never cover the line break and never overlap.
    for spans in &result.lines {
        assert!(spans.windows(2).all(|w| w[0].end <= w[1].start));
    }
}

#[test]
fn plain_text_is_not_highlighted() {
    let mut e = engine("notes.txt", "hello\nworld\n");
    let result = e.highlight_range(0, 3);
    assert!(result.exact);
    assert!(result.lines.iter().all(|l| l.is_empty()));
    assert!(!e.has_pending());
}

#[test]
fn checkpoints_are_taken_every_32_lines() {
    let text = python_text(200);
    let mut e = engine("a.py", &text);
    assert!(!e.step(Budget::unlimited()));
    let lines: Vec<usize> = e.checkpoints.iter().map(|c| c.line).collect();
    assert_eq!(lines, [0, 32, 64, 96, 128, 160, 192]);
    assert_eq!(e.lines_parsed(), 201); // the empty line after the last line break, too
    // A budgeted pass leaves a checkpoint where it stopped to resume from.
    let mut e = engine("a.py", &text);
    assert!(e.step(Budget::lines(50)));
    assert_eq!(
        e.checkpoints.iter().map(|c| c.line).collect::<Vec<_>>(),
        [0, 32, 50]
    );
    assert_checkpoints_are_exact(&mut e);
}

#[test]
fn a_one_char_edit_near_the_top_reparses_only_a_few_lines() {
    let text = python_text(5000);
    let mut doc = Doc::new(&text);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);
    assert_eq!(e.lines_parsed(), 5001);

    // Type a char into the identifier on line 10.
    let at = doc.buffer.line_start(10) + 6;
    doc.edit(at..at, "x");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    // The viewport (lines 0..50) first, then the background pass.
    e.highlight_range(0, 50);
    catch_up(&mut e);
    let reparsed = e.lines_parsed() - before;
    // Parsed: from checkpoint 0 to the viewport end (50 lines) and the early stop at line 64
    // (the pass from the checkpoint at 0 only needs to reach the checkpoint at 32).
    assert!(reparsed <= 50 + 2 * CP, "{reparsed} lines");
    // Without the viewport request, only the pass itself:
    let at = doc.buffer.line_start(10) + 6;
    doc.edit(at..at, "y");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    catch_up(&mut e);
    let reparsed = e.lines_parsed() - before;
    assert!(reparsed <= CP + 1, "{reparsed} lines");
    assert_checkpoints_are_exact(&mut e);
}

#[test]
fn an_edit_at_the_end_is_cheap_too() {
    let text = python_text(5000);
    let mut doc = Doc::new(&text);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);
    let end = doc.buffer.len_chars();
    doc.edit(end..end, "# done");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    let first = e.line_count() - 40;
    let result = e.highlight_range(first, e.line_count());
    assert!(result.exact);
    catch_up(&mut e);
    assert!(e.lines_parsed() - before <= 40 + 2 * CP);
}

#[test]
fn a_python_triple_quote_is_not_stopped_early() {
    let text = python_text(400);
    let mut doc = Doc::new(&text);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);

    // Open a triple-quoted string at line 5; nothing closes it, so every later line is inside
    // the string and no checkpoint can agree with the old (code) states: the pass must go on to
    // the end of the file.
    let at = doc.buffer.line_start(5);
    doc.edit(at..at, "x = \"\"\"\n");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    catch_up(&mut e);
    assert!(
        e.lines_parsed() - before >= 395,
        "the whole rest of the file must be re-parsed, got {}",
        e.lines_parsed() - before
    );
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.py", doc.buffer.rope())
    );
    assert_checkpoints_are_exact(&mut e);

    // Closing it 100 lines later changes everything back to code, but all checkpoints held
    // "inside a string": again no agreement until the end of the file.
    let close = doc.buffer.line_start(105);
    doc.edit(close..close, "\"\"\"\n");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    catch_up(&mut e);
    assert!(
        e.lines_parsed() - before >= 290,
        "{}",
        e.lines_parsed() - before
    );
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.py", doc.buffer.rope())
    );
    assert_checkpoints_are_exact(&mut e);

    // Removing both quotes restores the original text and colours.
    let open = doc.buffer.line_start(5);
    doc.edit(open..open + "x = \"\"\"\n".len(), "");
    let close = doc.buffer.line_start(104);
    doc.edit(close..close + 4, "");
    doc.sync(&mut e);
    catch_up(&mut e);
    assert_eq!(doc.buffer.text(), text);
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.py", &Rope::from_str(&text))
    );
}

#[test]
fn the_early_stop_fires_only_where_the_states_agree_again() {
    let text = python_text(400);
    let mut doc = Doc::new(&text);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);

    // Open the string at line 5 and close it at line 105 in one batch: the states differ in
    // between, so the pass cannot stop before line 105; right after it they agree with the old
    // (shifted) checkpoints again and it stops at the next one.
    let at = doc.buffer.line_start(5);
    doc.edit(at..at, "x = \"\"\"\n");
    let close = doc.buffer.line_start(105);
    doc.edit(close..close, "\"\"\"\n");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    catch_up(&mut e);
    let reparsed = e.lines_parsed() - before;
    assert!(
        reparsed >= 100,
        "parsing must go on until the string ends: {reparsed}"
    );
    assert!(reparsed <= 106 + 2 * CP, "and stop soon after: {reparsed}");
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.py", doc.buffer.rope())
    );
    assert_checkpoints_are_exact(&mut e);
}

#[test]
fn a_c_block_comment_is_not_stopped_early() {
    let mut text = String::new();
    for i in 0..300 {
        text.push_str(&format!("int f{i}(int a) {{ return a + {i}; }}\n"));
    }
    let mut doc = Doc::new(&text);
    let mut e = engine("a.c", &text);
    catch_up(&mut e);
    let at = doc.buffer.line_start(3);
    doc.edit(at..at, "/* open\n");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    catch_up(&mut e);
    assert!(e.lines_parsed() - before >= 295);
    // Everything after is a comment now.
    let result = e.highlight_range(200, 201);
    let lines = resolve(&mut e, &result.lines);
    assert!(lines[0].iter().all(|s| s.2));
    // Close it on line 40: the later lines are code again.
    let at = doc.buffer.line_start(40);
    doc.edit(at..at, "*/\n");
    doc.sync(&mut e);
    catch_up(&mut e);
    let result = e.highlight_range(200, 201);
    let lines = resolve(&mut e, &result.lines);
    assert!(lines[0].iter().any(|s| !s.2));
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.c", doc.buffer.rope())
    );
    assert_checkpoints_are_exact(&mut e);
}

#[test]
fn line_delta_edits_keep_later_lines_correct() {
    let text = python_text(300);
    let mut doc = Doc::new(&text);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);
    let lines = |e: &Engine| e.checkpoints.iter().map(|c| c.line).collect::<Vec<_>>();
    let old = lines(&e);

    // Insert three lines near the top, delete a line in the middle, join two lines.
    let at = doc.buffer.line_start(2);
    doc.edit(at..at, "a = 1\nb = 2\n# c\n");
    doc.sync(&mut e);
    // The checkpoints after the edit moved with the text.
    let moved: Vec<usize> = old.iter().map(|&l| if l > 2 { l + 3 } else { l }).collect();
    assert_eq!(lines(&e), moved);
    catch_up(&mut e);
    let start = doc.buffer.line_start(150);
    let end = doc.buffer.line_start(151);
    doc.edit(start..end, "");
    let join = doc.buffer.line_end(20);
    doc.edit(join..join + 1, "");
    doc.sync(&mut e);
    catch_up(&mut e);
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.py", doc.buffer.rope())
    );
    assert_checkpoints_are_exact(&mut e);
}

#[test]
fn several_edits_before_the_pass_runs_are_combined() {
    let text = python_text(600);
    let mut doc = Doc::new(&text);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);
    for line in [400, 20, 300, 21, 500] {
        let at = doc.buffer.line_start(line);
        doc.edit(at..at, "z = 0\n");
    }
    doc.sync(&mut e);
    // A viewport request in between must not break the bookkeeping.
    e.highlight_range(290, 330);
    e.step(Budget::lines(10));
    let at = doc.buffer.line_start(100);
    doc.edit(at..at, "\"\"\"\n");
    doc.sync(&mut e);
    catch_up(&mut e);
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.py", doc.buffer.rope())
    );
    assert_checkpoints_are_exact(&mut e);
}

#[test]
fn a_truncated_edit_log_restarts_from_the_text() {
    let text = python_text(100);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);
    let changed = format!("\"\"\"\n{text}");
    e.update(Rope::from_str(&changed), None);
    assert!(e.has_pending());
    catch_up(&mut e);
    assert_eq!(
        via_checkpoints(&mut e),
        from_scratch("a.py", &Rope::from_str(&changed))
    );
}

#[test]
fn lines_over_16_kib_are_not_parsed_and_leave_the_state_alone() {
    let long = "a".repeat(MAX_LINE_BYTES + 1);
    // The long line would open a docstring if it were parsed.
    let text = format!("x = \"\"\"{long}\nimport os\nclass A: pass\n");
    let mut e = engine("a.py", &text);
    let result = e.highlight_range(0, 3);
    let lines = resolve(&mut e, &result.lines);
    assert!(
        lines[0].is_empty(),
        "no spans on a line that was not parsed"
    );
    // The next lines are code, not string: the string never opened.
    assert!(lines[1].len() >= 2, "{:?}", lines[1]);
    assert!(lines[2].len() >= 3);
    // A line of exactly the limit is still parsed (the terminator counts).
    let just_fits = format!("x = \"{}\"\n", "a".repeat(MAX_LINE_BYTES - 7));
    assert_eq!(just_fits.len(), MAX_LINE_BYTES);
    let mut e = engine("a.py", &just_fits);
    assert!(!e.highlight_range(0, 1).lines[0].is_empty());
}

#[test]
fn a_jump_is_approximate_until_the_pass_catches_up() {
    // A docstring that starts on line 0 and ends on line 19 950 makes everything between look
    // like code to a parser that starts at line 19 700 with a fresh state.
    let mut text = String::from("\"\"\"\n");
    text.push_str(&python_text(19_948));
    text.push_str("\"\"\"\ndef g(): pass\n");
    let mut e = engine("a.py", &text);

    let result = e.highlight_range(19_900, 19_940);
    assert!(!result.exact, "nothing is known near line 19 900 yet");
    // At most the 200 lines of context and the range were parsed.
    assert!(e.lines_parsed() <= 200 + 40);
    assert!(!e.can_be_exact(19_900));
    let approximate = resolve(&mut e, &result.lines);

    // The background pass advances; a slice at a time.
    let mut slices = 0;
    while !e.can_be_exact(19_900) {
        e.step(Budget::lines(2000));
        slices += 1;
    }
    assert!(
        slices >= 9,
        "the exact region cannot be there before the pass is: {slices}"
    );
    let result = e.highlight_range(19_900, 19_940);
    assert!(result.exact);
    let exact = resolve(&mut e, &result.lines);
    assert_ne!(
        approximate, exact,
        "the approximation misses the open docstring"
    );

    catch_up(&mut e);
    let all = from_scratch("a.py", &Rope::from_str(&text));
    assert_eq!(exact, all[19_900..19_940]);
}

#[test]
fn approximation_uses_a_nearby_stale_checkpoint() {
    let text = python_text(2000);
    let mut doc = Doc::new(&text);
    let mut e = engine("a.py", &text);
    catch_up(&mut e);
    // An edit at the top makes everything stale but keeps the checkpoints.
    let at = doc.buffer.line_start(0);
    doc.edit(at..at, "\"\"\"\n");
    doc.sync(&mut e);
    let before = e.lines_parsed();
    let result = e.highlight_range(1500, 1540);
    assert!(!result.exact);
    assert!(e.lines_parsed() - before <= 32 + 40);
}

#[test]
fn cached_lines_are_not_parsed_again() {
    let text = python_text(400);
    let mut e = engine("a.py", &text);
    e.highlight_range(100, 140);
    let before = e.lines_parsed();
    let again = e.highlight_range(100, 140);
    assert_eq!(e.lines_parsed(), before);
    assert!(again.exact);
    // An overlapping request only parses the new lines (plus the lead-in from a checkpoint).
    e.highlight_range(120, 160);
    assert!(e.lines_parsed() - before <= 32 + 20 + 40);
}

#[test]
fn syntax_changes_reset_everything_but_the_same_syntax_does_not() {
    let text = "x = 1\n";
    let mut e = engine("a.py", text);
    catch_up(&mut e);
    assert!(!e.set_syntax(syntax_for("b.py")));
    assert!(!e.has_pending(), "same syntax: nothing is thrown away");
    assert!(e.set_syntax(syntax_for("a.c")));
    assert!(e.has_pending());
    assert!(e.set_syntax(syntax_for("a.txt")));
    assert!(!e.has_pending(), "plain text has nothing to parse");
}

// ----- the property: incremental == from scratch -------------------------------------------

#[derive(Debug, Clone)]
enum Op {
    Insert {
        at: f64,
        text: String,
    },
    Delete {
        at: f64,
        len: usize,
    },
    /// Gives the engine the edits so far.
    Sync,
    /// Asks for a window of lines (after syncing).
    View {
        at: f64,
        len: usize,
    },
    /// Runs a short slice of the background pass (after syncing).
    Step {
        lines: usize,
    },
}

const TOKENS: &[&str] = &[
    "\n", "\n", "\n\n", "\"\"\"", "'''", "\"", "'", "#", "/*", "*/", "//", "```", "a", "x", " ",
    "    ", "(", ")", ":", "def f():", "int x;", "\\", "*", "_", "- ", "`", "# TODO ", "\u{e9}",
    "\u{4e2d}",
];

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0.0..1.0f64, prop::collection::vec(prop::sample::select(TOKENS), 1..5))
            .prop_map(|(at, parts)| Op::Insert { at, text: parts.concat() }),
        2 => (0.0..1.0f64, 1..40usize).prop_map(|(at, len)| Op::Delete { at, len }),
        1 => Just(Op::Sync),
        1 => (0.0..1.0f64, 1..30usize).prop_map(|(at, len)| Op::View { at, len }),
        1 => (1..80usize).prop_map(|lines| Op::Step { lines }),
    ]
}

const PYTHON_LINES: &[&str] = &[
    "def f(x):",
    "    return x + 1",
    "x = \"abc\"",
    "\"\"\"",
    "# comment TODO",
    "    '''doc'''",
    "class A(object):",
    "'''",
    "s = 'it\\'s'",
    "",
    "if x: pass  # why",
    "y = f\"{x}\"",
];

const C_LINES: &[&str] = &[
    "int main(void) {",
    "    return 0;",
    "}",
    "/* comment",
    "   more */",
    "// line",
    "#include <stdio.h>",
    "char *s = \"str\";",
    "",
    "/*",
    "*/",
    "#define X 1 /* c */",
];

const MARKDOWN_LINES: &[&str] = &[
    "# Title",
    "text with *emphasis* and `code`",
    "```",
    "```python",
    "def f(): pass",
    "* item",
    "",
    "> quote",
    "[link](http://x)",
    "**bold**",
    "    indented code",
    "---",
];

fn arb_doc(pool: &'static [&'static str]) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(pool), 1..70).prop_map(|lines| lines.join("\n"))
}

fn char_at(buffer: &TextBuffer, fraction: f64) -> usize {
    (fraction * (buffer.len_chars() + 1) as f64) as usize
}

fn check_equivalence(path: &str, base: &str, ops: &[Op]) {
    let mut doc = Doc::new(base);
    let mut e = engine(path, base);
    for op in ops {
        match op {
            Op::Insert { at, text } => {
                let at = char_at(&doc.buffer, *at);
                doc.edit(at..at, text);
            }
            Op::Delete { at, len } => {
                let at = char_at(&doc.buffer, *at);
                doc.edit(at..at + len, "");
            }
            Op::Sync => doc.sync(&mut e),
            Op::View { at, len } => {
                doc.sync(&mut e);
                let line = (at * doc.buffer.line_count() as f64) as usize;
                e.highlight_range(line, line + len);
            }
            Op::Step { lines } => {
                doc.sync(&mut e);
                e.step(Budget::lines(*lines));
            }
        }
    }
    doc.sync(&mut e);
    catch_up(&mut e);
    assert_checkpoints_are_exact(&mut e);
    let incremental = via_checkpoints(&mut e);
    let expected = from_scratch(path, doc.buffer.rope());
    assert_eq!(incremental.len(), expected.len());
    for (i, (a, b)) in incremental.iter().zip(&expected).enumerate() {
        assert_eq!(a, b, "line {i} of {:?}", doc.buffer.text());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(150))]

    /// **Validates: Requirements 42.3** (Property 31): after random edits the incremental
    /// highlighter equals highlighting the final text from scratch, for every line, and every
    /// checkpoint holds the true parser state.
    #[test]
    fn incremental_highlighting_equals_full_rehighlighting_python(
        base in arb_doc(PYTHON_LINES),
        ops in prop::collection::vec(arb_op(), 1..14),
    ) {
        check_equivalence("t.py", &base, &ops);
    }

    #[test]
    fn incremental_highlighting_equals_full_rehighlighting_c(
        base in arb_doc(C_LINES),
        ops in prop::collection::vec(arb_op(), 1..14),
    ) {
        check_equivalence("t.c", &base, &ops);
    }

    #[test]
    fn incremental_highlighting_equals_full_rehighlighting_markdown(
        base in arb_doc(MARKDOWN_LINES),
        ops in prop::collection::vec(arb_op(), 1..14),
    ) {
        check_equivalence("t.md", &base, &ops);
    }
}

/// Like [`arb_op`], with large deletions and multi-line pastes, which move and drop checkpoints.
fn arb_big_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => arb_op(),
        2 => (0.0..1.0f64, 300..3000usize).prop_map(|(at, len)| Op::Delete { at, len }),
        2 => (0.0..1.0f64, prop::collection::vec(prop::sample::select(PYTHON_LINES), 5..120))
            .prop_map(|(at, lines)| Op::Insert { at, text: lines.join("\n") + "\n" }),
    ]
}

/// The property again, on documents long enough to have several checkpoints so that the early
/// stop and the shifting of checkpoints are really exercised (the documents above have 1–2).
#[test]
fn equivalence_on_documents_with_many_checkpoints() {
    use proptest::test_runner::{Config, TestRunner};
    let mut runner = TestRunner::new(Config::with_cases(40));
    let strategy = (
        prop::collection::vec(prop::sample::select(PYTHON_LINES), 150..400)
            .prop_map(|lines| lines.join("\n")),
        prop::collection::vec(arb_big_op(), 1..25),
    );
    runner
        .run(&strategy, |(base, ops)| {
            check_equivalence("t.py", &base, &ops);
            Ok(())
        })
        .unwrap();
}
