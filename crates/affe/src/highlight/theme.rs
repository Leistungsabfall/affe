//! Conversion of syntect styles to igel styles, and scope helpers.

use igel::{Color, Style};
use syntect::highlighting::{FontStyle, Style as SyntectStyle};
use syntect::parsing::{Scope, ScopeStack};

/// Converts a syntect style to a igel style: the foreground colour as 24-bit RGB and bold,
/// italic and underline from the font style.
///
/// The theme's background is deliberately dropped (Affe keeps its own `#ccc bg:#333` default,
/// Requirement 6.2), and attributes the font style does not set stay `None` so that they inherit
/// from the style below.
pub fn to_igel_style(style: SyntectStyle) -> Style {
    let fg = style.foreground;
    let mut out = Style::new().with_fg(Color::Rgb(fg.r, fg.g, fg.b));
    if style.font_style.contains(FontStyle::BOLD) {
        out = out.with_bold(true);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        out = out.with_italic(true);
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        out = out.with_underline(true);
    }
    out
}

/// `true` if `scope` is a comment scope, i.e. `comment` or one of its children
/// (`comment.line.number-sign`, `comment.block`, …).
fn is_comment_scope(scope: Scope) -> bool {
    Scope::new("comment").is_ok_and(|comment| comment.is_prefix_of(scope))
}

/// `true` if the scope stack of a span contains a comment scope. The TODO overlay uses this to
/// find comments (Requirement 42.4).
pub fn is_comment(stack: &ScopeStack) -> bool {
    stack.as_slice().iter().copied().any(is_comment_scope)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;
    use syntect::highlighting::Color as SyntectColor;

    fn style(font_style: FontStyle) -> SyntectStyle {
        SyntectStyle {
            foreground: SyntectColor {
                r: 0xa6,
                g: 0xe2,
                b: 0x2e,
                a: 0xff,
            },
            background: SyntectColor {
                r: 0x27,
                g: 0x28,
                b: 0x22,
                a: 0xff,
            },
            font_style,
        }
    }

    #[test]
    fn foreground_becomes_rgb_and_background_is_dropped() {
        let converted = to_igel_style(style(FontStyle::empty()));
        assert_eq!(converted.fg, Some(Color::Rgb(0xa6, 0xe2, 0x2e)));
        assert_eq!(converted.bg, None);
        assert_eq!(converted.bold, None);
        assert_eq!(converted.italic, None);
        assert_eq!(converted.underline, None);
    }

    #[test]
    fn font_style_flags_map_to_attributes() {
        let converted = to_igel_style(style(FontStyle::BOLD | FontStyle::UNDERLINE));
        assert_eq!(converted.bold, Some(true));
        assert_eq!(converted.underline, Some(true));
        assert_eq!(converted.italic, None);
        let converted = to_igel_style(style(FontStyle::ITALIC));
        assert_eq!(converted.italic, Some(true));
        assert_eq!(converted.bold, None);
    }

    #[test]
    fn comment_scopes_are_detected_anywhere_in_the_stack() {
        let stack = |s: &str| ScopeStack::from_str(s).unwrap();
        assert!(is_comment(&stack(
            "source.python comment.line.number-sign.python"
        )));
        assert!(is_comment(&stack(
            "source.c comment.block.c punctuation.definition.comment.c"
        )));
        assert!(is_comment(&stack("text.plain.comments comment")));
        assert!(!is_comment(&stack("source.python string.quoted")));
        // Only a leading `comment` atom counts: `commentary` is not a comment, and neither is a
        // scope that merely has `comment` further right (`punctuation.definition.comment`).
        assert!(!is_comment(&stack("source.x commentary.foo")));
        assert!(!is_comment(&stack(
            "source.x punctuation.definition.comment.x"
        )));
        assert!(!is_comment(&ScopeStack::new()));
    }
}
