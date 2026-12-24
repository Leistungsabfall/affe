//! `--print`: highlights a whole text once and writes it as ANSI-coloured text (Requirement 42.5).
//!
//! Whole-file highlighting is acceptable here because it runs exactly once and nothing waits for
//! it (the editor highlights incrementally, see the design).
//!
//! Output rules:
//! - foreground colours only; the theme's background is never written (Requirement 6.2);
//! - 24-bit colours if `COLORTERM` says `truecolor`/`24bit`, else the 256-colour palette
//!   (`igel::RenderOptions`, same detection as the editor); italic is suppressed on `TERM=screen*`;
//! - colours are always written, also when stdout is not a terminal and regardless of `NO_COLOR`
//!   (the Python editor always printed formatted text, too);
//! - every line ends with a reset *before* its newline, so no style leaks into the next line, and
//!   the text itself is reproduced byte for byte (no trailing newline is added).

use std::io::{self, Write};

use igel::{Color, RenderOptions, Style};
use syntect::easy::HighlightLines;
use syntect::highlighting::Theme;
use syntect::parsing::{SyntaxReference, SyntaxSet};

use super::theme::to_igel_style;

/// Resets all attributes.
const RESET: &str = "\x1b[0m";

/// Writes `text`, highlighted with `syntax` and `theme`, to `out`.
pub fn write_highlighted(
    out: &mut impl Write,
    text: &str,
    set: &SyntaxSet,
    syntax: &SyntaxReference,
    theme: &Theme,
    options: RenderOptions,
) -> io::Result<()> {
    let mut highlighter = HighlightLines::new(syntax, theme);
    // The escape sequence currently in effect (`None` after a reset).
    let mut active: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let spans = highlighter
            .highlight_line(line, set)
            .map_err(|e| io::Error::other(e.to_string()))?;
        for (style, piece) in spans {
            let (body, newline) = match piece.strip_suffix('\n') {
                Some(body) => (body, true),
                None => (piece, false),
            };
            if !body.is_empty() {
                let wanted = sgr(to_igel_style(style), options);
                if active.as_deref() != Some(wanted.as_str()) {
                    out.write_all(wanted.as_bytes())?;
                    active = Some(wanted);
                }
                out.write_all(body.as_bytes())?;
            }
            if newline {
                if active.take().is_some() {
                    out.write_all(RESET.as_bytes())?;
                }
                out.write_all(b"\n")?;
            }
        }
    }
    if active.is_some() {
        out.write_all(RESET.as_bytes())?;
    }
    Ok(())
}

/// The escape sequence that switches from the reset state to `style`: `ESC [ 0 ; … m`.
fn sgr(style: Style, options: RenderOptions) -> String {
    let style = style.quantize(options.color_depth);
    let mut params = String::from("0");
    if style.bold == Some(true) {
        params.push_str(";1");
    }
    if style.italic == Some(true) && !options.suppress_italic {
        params.push_str(";3");
    }
    if style.underline == Some(true) {
        params.push_str(";4");
    }
    match style.fg {
        Some(Color::Rgb(r, g, b)) => params.push_str(&format!(";38;2;{r};{g};{b}")),
        Some(Color::Indexed(n)) => params.push_str(&format!(";38;5;{n}")),
        Some(Color::Default) | None => {}
    }
    format!("\x1b[{params}m")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::{assets, mapping};
    use igel::{ColorDepth, rgb_to_ansi256};

    const PYTHON: &str = "# hi\ndef f(x):\n    return \"s\" + x\n";

    fn render(path: &str, text: &str, depth: ColorDepth, suppress_italic: bool) -> String {
        let set = assets::syntaxes();
        let syntax = mapping::select_syntax_for_text(set, path, text);
        let mut out = Vec::new();
        write_highlighted(
            &mut out,
            text,
            set,
            syntax,
            assets::theme(),
            RenderOptions::new(depth, suppress_italic),
        )
        .unwrap();
        String::from_utf8(out).unwrap()
    }

    /// Removes SGR escape sequences (`ESC [ … m`).
    fn strip_escapes(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for c in chars.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn text_round_trips_when_escapes_are_stripped() {
        for text in [
            PYTHON,
            "",
            "x",
            "no newline at end",
            "a\n\n\nb\n",
            "é世\t\n",
        ] {
            let rendered = render("t.py", text, ColorDepth::TrueColor, false);
            assert_eq!(strip_escapes(&rendered), text);
        }
    }

    #[test]
    fn true_colour_uses_24_bit_sequences() {
        let out = render("t.py", PYTHON, ColorDepth::TrueColor, false);
        assert!(out.contains("\x1b[0;38;2;"), "{out:?}");
        assert!(!out.contains(";38;5;"), "{out:?}");
    }

    #[test]
    fn indexed_colour_uses_256_colour_sequences() {
        let out = render("t.py", PYTHON, ColorDepth::Ansi256, false);
        assert!(out.contains("\x1b[0;38;5;"), "{out:?}");
        assert!(!out.contains(";38;2;"), "{out:?}");
    }

    #[test]
    fn every_line_is_reset_before_its_newline_and_no_background_is_set() {
        let out = render("t.py", PYTHON, ColorDepth::TrueColor, false);
        for line in out.split_inclusive('\n') {
            if line.len() > 1 {
                assert!(line.ends_with("\x1b[0m\n"), "{line:?}");
            }
        }
        // 48 = background colour parameter (`;48;` or `[48;`); 4x single digits would be too
        // loose, so check the 24-bit/256-colour background forms only.
        assert!(!out.contains(";48;"), "{out:?}");
    }

    #[test]
    fn text_without_trailing_newline_is_reset_at_the_end() {
        let out = render("t.py", "x = 1", ColorDepth::TrueColor, false);
        assert!(out.ends_with("\x1b[0m"), "{out:?}");
        assert_eq!(strip_escapes(&out), "x = 1");
    }

    #[test]
    fn sgr_writes_bold_italic_underline_and_respects_suppressed_italic() {
        let style = Style::new()
            .with_fg(Color::Rgb(255, 0, 0))
            .with_bold(true)
            .with_italic(true)
            .with_underline(true);
        let options = RenderOptions::new(ColorDepth::TrueColor, false);
        assert_eq!(sgr(style, options), "\x1b[0;1;3;4;38;2;255;0;0m");
        let screen = RenderOptions::new(ColorDepth::TrueColor, true);
        assert_eq!(sgr(style, screen), "\x1b[0;1;4;38;2;255;0;0m");
        let low = RenderOptions::new(ColorDepth::Ansi256, false);
        let expected = format!("\x1b[0;1;3;4;38;5;{}m", rgb_to_ansi256(255, 0, 0));
        assert_eq!(sgr(style, low), expected);
    }

    #[test]
    fn comments_get_a_different_colour_than_code() {
        let out = render("t.py", "# c\nx = 1\n", ColorDepth::TrueColor, false);
        let comment_sgr = out.lines().next().unwrap().split('m').next().unwrap();
        let code_sgr = out.lines().nth(1).unwrap().split('m').next().unwrap();
        assert_ne!(comment_sgr, code_sgr);
    }
}
