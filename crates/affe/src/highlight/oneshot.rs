//! One-shot highlighting of a whole (small) text into the span lists of igel's `ScrollView`.
//!
//! The Readme and Changelog dialogs use it for Markdown. It parses the complete text on the
//! calling thread, which is fine for a text of this size (the Readme takes a few milliseconds)
//! and is done once when the dialog opens; the editor itself never does this (it highlights
//! incrementally on its worker).

use igel::widgets::Span;
use syntect::easy::HighlightLines;
use syntect::highlighting::Theme;
use syntect::parsing::{SyntaxReference, SyntaxSet};

use super::theme::to_igel_style;

/// Highlights `text` with `syntax`: one list of spans per line (split at `\n`, the way
/// `ScrollView` splits its text). Spans use char offsets and carry the foreground colour and the
/// font style only. A line the highlighter fails on is left unstyled.
pub fn line_spans(
    text: &str,
    set: &SyntaxSet,
    syntax: &SyntaxReference,
    theme: &Theme,
) -> Vec<Vec<Span>> {
    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut lines = Vec::new();
    for line in text.split_inclusive('\n') {
        let Ok(pieces) = highlighter.highlight_line(line, set) else {
            lines.push(Vec::new());
            continue;
        };
        let mut spans = Vec::new();
        let mut start = 0;
        for (style, piece) in pieces {
            let visible = piece.strip_suffix('\n').unwrap_or(piece);
            let end = start + visible.chars().count();
            if end > start {
                spans.push(Span {
                    range: start..end,
                    style: to_igel_style(style),
                });
            }
            start = end;
        }
        lines.push(spans);
    }
    // `ScrollView` has a last, empty line after a final line break.
    if text.ends_with('\n') {
        lines.push(Vec::new());
    }
    lines
}

/// [`line_spans`] with the embedded syntax called `name` (for instance `"Markdown"`) and theme.
/// `None` if the syntax set has no such syntax.
pub fn highlight_named(text: &str, name: &str) -> Option<Vec<Vec<Span>>> {
    let set = super::assets::syntaxes();
    let syntax = set.find_syntax_by_name(name)?;
    Some(line_spans(text, set, syntax, super::assets::theme()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_headings_and_code_get_styled_spans() {
        let text = "# Title\n\nSome `code` here\n";
        let lines = highlight_named(text, "Markdown").expect("the Markdown syntax is embedded");
        assert_eq!(
            lines.len(),
            4,
            "three lines and the empty one after the break"
        );
        let heading = &lines[0];
        assert!(!heading.is_empty());
        assert!(
            heading
                .iter()
                .all(|s| s.style.fg.is_some() && s.style.bg.is_none())
        );
        // The spans of a line tile its text without overlap or going past its end.
        let mut end = 0;
        for span in heading {
            assert!(span.range.start >= end && span.range.end <= "# Title".chars().count());
            end = span.range.end;
        }
        assert!(lines[3].is_empty());
    }

    #[test]
    fn wide_and_combining_chars_count_as_chars_not_bytes() {
        let lines = highlight_named("é世 `x`\n", "Markdown").unwrap();
        let max = lines[0].iter().map(|s| s.range.end).max().unwrap();
        assert!(max <= "é世 `x`".chars().count());
    }

    #[test]
    fn unknown_syntax_is_none() {
        assert!(highlight_named("x", "No Such Syntax").is_none());
    }
}
