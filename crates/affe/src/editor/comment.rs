//! Ctrl+K / Ctrl+/: toggles line comments (`handle_comment` of the Python editor).
//!
//! # Markers
//!
//! [`comment_markers`] picks the prefix and suffix from the file path with the design's
//! "Comment prefix table" (a tweaked version of the Python lists, see Requirement 25.3 to 25.10).
//!
//! # Single line (no selection)
//!
//! At the line's indentation, if the text after it starts with the prefix, the prefix and one
//! following space are removed, and so are the suffix and one space before it when the line ends
//! with it; otherwise `prefix + ' '` is inserted and, for a non-empty suffix, `' ' + suffix` is
//! appended to the line. The cursor then moves to the start of the next line when there is one.
//! Without a next line it stays on the line: after the inserted prefix when commenting, and at
//! `indentation + max(0, column - indentation - removed)` when uncommenting (Python's
//! compensation for the removed text, clamped to the shortened line).
//!
//! # Several lines (non-empty selection)
//!
//! The selection is left, and every selected line is processed with the cursor placed at the
//! original cursor column of the cursor line, like the Python loop; the cursor ends up where the
//! last line leaves it. The **mode** is *uncomment* only if there is a non-blank selected line
//! and every non-blank selected line starts with the prefix after its *own* indentation
//! (Requirement 10.6: Python tested all lines at the cursor line's indentation, including blank
//! ones). Commenting inserts the prefix at the smallest indentation of the selected lines (blank
//! lines included, as in Python), on every line, blank ones too, so `# ` also covers empty
//! lines; uncommenting removes the prefix at each line's own indentation and leaves blank lines
//! alone (Python would have commented them).
//!
//! The whole command is one undo step.

use igel::TextBuffer;

use super::text_helper::{indentation, is_blank, selected_lines};

/// The suffix lists of the "Comment prefix table" in the design, in lookup order: the first row
/// with a matching suffix wins. `jenkinsfile` has no dot on purpose: it matches files such as
/// `ReleaseJenkinsFile`.
const COMMENT_TABLE: &[(&str, &str, &[&str])] = &[
    (
        "//",
        "",
        &[
            ".c",
            ".h",
            ".cpp",
            ".hpp",
            ".cc",
            ".hh",
            ".c++",
            ".h++",
            ".cp",
            ".cxx",
            ".hxx",
            ".ino",
            ".java",
            ".groovy",
            ".gradle",
            ".cs",
            ".go",
            ".php",
            ".js",
            ".jsx",
            ".mjs",
            ".cjs",
            ".ts",
            ".tsx",
            ".rs",
            ".kt",
            ".kts",
            ".swift",
            ".scala",
            ".dart",
            ".zig",
            ".proto",
            ".plantuml",
            ".puml",
            ".pu",
            ".scss",
            ".less",
            ".sass",
            "jenkinsfile",
        ],
    ),
    ("/*", "*/", &[".css"]),
    (
        "<!--",
        "-->",
        &[
            ".xml",
            ".html",
            ".htm",
            ".xhtml",
            ".launch",
            ".svg",
            ".xsl",
            ".xslt",
            ".xsd",
            ".md",
            ".markdown",
        ],
    ),
    (
        "%",
        "",
        &[
            ".tex", ".sty", ".cls", ".bib", ".aux", ".toc", ".ps", ".erl", ".hrl",
        ],
    ),
    (
        "--",
        "",
        &[".sql", ".lua", ".hs", ".elm", ".ada", ".adb", ".ads"],
    ),
    ("REM", "", &[".bat", ".cmd"]),
    (
        ";",
        "",
        &[
            ".ahk", ".lisp", ".lsp", ".el", ".clj", ".cljs", ".scm", ".rkt",
        ],
    ),
];

/// The comment markers `(prefix, suffix)` for the file at `path`: the first row of the table
/// whose suffix list matches the end of the lowercased path, else `("#", "")`.
pub fn comment_markers(path: &str) -> (&'static str, &'static str) {
    let path = path.to_lowercase();
    COMMENT_TABLE
        .iter()
        .find(|(_, _, endings)| endings.iter().any(|ending| path.ends_with(ending)))
        .map_or(("#", ""), |&(prefix, suffix, _)| (prefix, suffix))
}

/// Whether line `line` has `prefix` right after the first `indent` chars.
fn has_prefix_at(buf: &TextBuffer, line: usize, indent: usize, prefix: &str) -> bool {
    let start = buf.line_start(line) + indent;
    let end = buf.line_end(line);
    start <= end && buf.slice(start..end).starts_with(prefix)
}

/// Toggles the comment of the cursor's line or of the selected lines with `prefix` and `suffix`
/// (see the module docs). A read-only buffer is left alone.
pub fn toggle_comment(buf: &mut TextBuffer, prefix: &str, suffix: &str) {
    if buf.is_read_only() {
        return;
    }
    buf.transaction(|buf| {
        if buf.selection_range().is_none() {
            let (line, col) = buf.cursor_line_col();
            let indent = indentation(buf, line);
            let uncomment = has_prefix_at(buf, line, indent, prefix);
            toggle_line(buf, line, col, indent, uncomment, prefix, suffix);
        } else {
            toggle_lines(buf, prefix, suffix);
        }
    });
}

fn toggle_lines(buf: &mut TextBuffer, prefix: &str, suffix: &str) {
    let (first, last) = selected_lines(buf).expect("called with a selection");
    buf.clear_selection();
    let (_, column) = buf.cursor_line_col();

    let indents: Vec<usize> = (first..=last).map(|l| indentation(buf, l)).collect();
    let smallest = indents.iter().copied().min().unwrap_or(0);
    let mut non_blank = (first..=last).filter(|&l| !is_blank(buf, l)).peekable();
    let uncomment = non_blank.peek().is_some()
        && non_blank.all(|l| has_prefix_at(buf, l, indents[l - first], prefix));

    for line in first..=last {
        let col = column.min(buf.line_len(line));
        if !uncomment {
            toggle_line(buf, line, col, smallest, false, prefix, suffix);
        } else if is_blank(buf, line) {
            buf.set_cursor(buf.line_start(line) + col);
            move_to_next_line(buf, line);
        } else {
            toggle_line(buf, line, col, indents[line - first], true, prefix, suffix);
        }
    }
}

/// Comments (or, with `uncomment`, uncomments) `line` at `indent` with the cursor at `col`
/// before the edit, then moves to the next line if there is one.
fn toggle_line(
    buf: &mut TextBuffer,
    line: usize,
    col: usize,
    indent: usize,
    uncomment: bool,
    prefix: &str,
    suffix: &str,
) {
    let line_start = buf.line_start(line);
    let at = line_start + indent;
    if uncomment {
        let prefix_len = prefix.chars().count();
        let mut removed = prefix_len;
        if buf.char_at(at + prefix_len) == Some(' ') {
            removed += 1;
        }
        buf.delete_range(at..at + removed);
        let new_col = indent + col.saturating_sub(indent + removed);

        if !suffix.is_empty() {
            let end = buf.line_end(line);
            let rest = buf.slice(at..end);
            if rest.ends_with(suffix) {
                let suffix_len = suffix.chars().count();
                let mut remove = suffix_len;
                if rest.chars().count() > suffix_len
                    && buf.char_at(end - suffix_len - 1) == Some(' ')
                {
                    remove += 1;
                }
                buf.delete_range(end - remove..end);
            }
        }
        let end = buf.line_end(line);
        buf.set_cursor((line_start + new_col).min(end));
    } else {
        let inserted = format!("{prefix} ");
        buf.replace_range(at..at, &inserted);
        if !suffix.is_empty() {
            let end = buf.line_end(line);
            buf.replace_range(end..end, &format!(" {suffix}"));
        }
        buf.set_cursor(at + inserted.chars().count());
    }
    move_to_next_line(buf, line);
}

/// `move_cursor_to_next_line`, if `line` has a next line.
fn move_to_next_line(buf: &mut TextBuffer, line: usize) {
    if line + 1 < buf.line_count() {
        buf.set_cursor(buf.line_start(line + 1));
    }
}

#[cfg(test)]
mod tests;
