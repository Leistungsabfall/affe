//! Grapheme iteration and terminal cell width.
//!
//! Terminals disagree with the raw Unicode tables about how wide many emoji are, so widths are
//! computed per *grapheme cluster* with these rules:
//!
//! - ASCII text takes a fast path: every byte is its own grapheme (except `\r\n`, which is one
//!   grapheme) and every printable byte is 1 cell wide. Control characters and `\r\n` are 0 cells.
//! - Regional-indicator pairs (flags) are 2 cells, and so is a lone regional indicator (`🇦`): it
//!   has emoji presentation, so terminals draw it as a wide letter.
//! - Emoji ZWJ sequences (`👨‍👩‍👧‍👦`, `🧑‍🧑‍🧒‍🧒`, `🐦‍🔥`, ...) are 2 cells.
//! - A cluster containing U+FE0F (emoji presentation selector) is 2 cells, including keycaps
//!   (`1️⃣`) and `❤️`.
//! - Text-presentation emoji without U+FE0F (`❤`, `☀`) and clusters containing U+FE0E are 1 cell.
//! - A skin-tone modifier (U+1F3FB..U+1F3FF) on an `Emoji_Modifier_Base` (`👍🏽`, optionally with
//!   U+FE0F between them) makes the cluster a 2-cell emoji. A *stray* modifier (after anything
//!   else: `🚀🏽`, ` 🏽`, a second modifier `👍🏻🏿`) is drawn as a separate 2-cell swatch and adds 2
//!   cells; a modifier anywhere after a joiner adds nothing. A flag with a stray modifier falls
//!   apart into wide letters (2 cells each).
//! - A joiner only forms a 2-cell ZWJ sequence when the cluster starts with an emoji (a pictograph,
//!   regional indicator or keycap base); after other characters (`!‍😀`) the parts are summed.
//! - Everything else is the sum of the `unicode-width` widths of its code points, capped at 2, so
//!   combining marks add nothing (`e\u{301}` is 1 cell) and wide CJK/emoji code points are 2.
//!
//! The modifier and joiner rules were measured in iTerm2. Widths are capped at
//! [`MAX_GRAPHEME_WIDTH`].

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

/// The largest width [`grapheme_width`] returns (only reachable with dozens of stray modifiers).
pub const MAX_GRAPHEME_WIDTH: usize = u8::MAX as usize;

const ZWJ: char = '\u{200D}';
const VARIATION_SELECTOR_TEXT: char = '\u{FE0E}';
const VARIATION_SELECTOR_EMOJI: char = '\u{FE0F}';
const COMBINING_ENCLOSING_KEYCAP: char = '\u{20E3}';

/// A grapheme cluster together with its position and display width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphemeCell<'a> {
    /// The grapheme cluster text.
    pub text: &'a str,
    /// Byte offset of the cluster in the source string.
    pub offset: usize,
    /// Number of terminal cells the cluster occupies (0 up to [`MAX_GRAPHEME_WIDTH`]).
    pub width: usize,
}

/// Iterator over the grapheme clusters of a string; see [`graphemes`].
#[derive(Debug, Clone)]
pub struct Graphemes<'a> {
    inner: GraphemesInner<'a>,
}

#[derive(Debug, Clone)]
enum GraphemesInner<'a> {
    Ascii(&'a str),
    Unicode(unicode_segmentation::Graphemes<'a>),
}

impl<'a> Iterator for Graphemes<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        match &mut self.inner {
            GraphemesInner::Unicode(it) => it.next(),
            GraphemesInner::Ascii(rest) => {
                if rest.is_empty() {
                    return None;
                }
                // `\r\n` is the only multi-byte grapheme in ASCII text.
                let len = if rest.starts_with("\r\n") { 2 } else { 1 };
                let (head, tail) = rest.split_at(len);
                *rest = tail;
                Some(head)
            }
        }
    }
}

/// Iterates over the grapheme clusters of `s`. ASCII input skips Unicode segmentation entirely.
pub fn graphemes(s: &str) -> Graphemes<'_> {
    let inner = if s.is_ascii() {
        GraphemesInner::Ascii(s)
    } else {
        GraphemesInner::Unicode(s.graphemes(true))
    };
    Graphemes { inner }
}

/// Iterates over the grapheme clusters of `s` with their byte offsets and cell widths.
pub fn grapheme_cells(s: &str) -> impl Iterator<Item = GraphemeCell<'_>> {
    let mut offset = 0;
    graphemes(s).map(move |text| {
        let cell = GraphemeCell {
            text,
            offset,
            width: grapheme_width(text),
        };
        offset += text.len();
        cell
    })
}

/// Returns the number of terminal cells occupied by a single grapheme cluster (usually 0, 1 or 2;
/// more for clusters with stray skin-tone modifiers).
///
/// The input is expected to be one cluster as produced by [`graphemes`]; for longer input the
/// result is that of treating the whole string as a single cluster.
pub fn grapheme_width(g: &str) -> usize {
    let mut chars = g.chars();
    let Some(first) = chars.next() else {
        return 0;
    };
    let Some(second) = chars.next() else {
        return if is_regional_indicator(first) {
            2
        } else {
            char_width(first)
        };
    };

    if first.is_ascii() && second.is_ascii() && g.len() == 2 {
        // `\r\n` (the only ASCII multi-char grapheme).
        return 0;
    }

    let mut has_zwj = false;
    let mut has_text_selector = false;
    let mut has_emoji_selector = false;
    let mut has_keycap = false;
    let mut has_pictographic = false;
    let mut has_skin_tone = false;
    let mut regional_indicators = 0;
    let mut stray_modifiers = 0;
    // Whether a skin-tone modifier here would apply to the preceding character.
    let mut modifier_applies = false;
    let mut sum = 0;
    for (i, c) in g.chars().enumerate() {
        if i > 0 && is_emoji_modifier(c) {
            has_pictographic = true;
            if has_zwj {
                // Terminals ignore a modifier anywhere after a joiner.
            } else if modifier_applies {
                has_skin_tone = true;
            } else {
                stray_modifiers += 1;
            }
            modifier_applies = false;
            continue;
        }
        match c {
            ZWJ => has_zwj = true,
            VARIATION_SELECTOR_TEXT => has_text_selector = true,
            // The emoji selector may sit between a modifier base and its modifier.
            VARIATION_SELECTOR_EMOJI => {
                has_emoji_selector = true;
                continue;
            }
            COMBINING_ENCLOSING_KEYCAP => has_keycap = true,
            _ => {
                if is_regional_indicator(c) {
                    regional_indicators += 1;
                }
                has_pictographic |= is_pictographic(c);
                sum += char_width(c);
            }
        }
        modifier_applies = is_emoji_modifier_base(c);
    }

    let base = if regional_indicators > 0 {
        // A stray modifier breaks a flag apart: every indicator is drawn as a wide letter.
        if stray_modifiers > 0 {
            2 * regional_indicators
        } else {
            2
        }
    } else if has_text_selector && !has_emoji_selector {
        sum.min(1)
    } else if has_skin_tone
        || (has_emoji_selector && (!first.is_ascii() || has_keycap))
        || (has_zwj && has_pictographic && is_emoji_start(first))
    {
        2
    } else if has_zwj {
        // A joiner after a non-emoji character joins nothing: its parts are drawn side by side.
        sum
    } else {
        sum.min(2)
    };
    // A modifier that does not apply to an emoji is drawn as a separate colour swatch.
    (base + 2 * stray_modifiers).min(MAX_GRAPHEME_WIDTH)
}

/// Returns the number of terminal cells occupied by `s`: the sum of its grapheme widths.
pub fn str_width(s: &str) -> usize {
    if s.is_ascii() {
        // Printable ASCII is 1 cell; control characters (including `\r\n`) are 0.
        return s.bytes().filter(|b| (0x20..0x7F).contains(b)).count();
    }
    graphemes(s).map(grapheme_width).sum()
}

/// Whether terminals are known to disagree about the width of the grapheme cluster `g`: emoji,
/// regional indicators and clusters of several code points (joiners, selectors, modifiers,
/// combining marks). Plain single code points (`a`, `ä`, `─`, `世`) are reliable.
pub fn width_may_vary(g: &str) -> bool {
    if g.is_ascii() {
        return false;
    }
    let mut chars = g.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    chars.next().is_some() || is_pictographic(first) || is_regional_indicator(first)
}

fn char_width(c: char) -> usize {
    // Control characters have no width (`None`); never negative.
    c.width().unwrap_or(0)
}

fn is_regional_indicator(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// The skin-tone modifiers U+1F3FB..U+1F3FF.
fn is_emoji_modifier(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

/// A character that can start an emoji ZWJ sequence: a pictograph, a regional indicator or a
/// keycap base.
fn is_emoji_start(c: char) -> bool {
    is_pictographic(c) || is_regional_indicator(c) || c.is_ascii_digit() || c == '#' || c == '*'
}

/// `Emoji_Modifier_Base` from Unicode 16 `emoji-data.txt`: the characters a skin-tone modifier
/// applies to.
fn is_emoji_modifier_base(c: char) -> bool {
    matches!(c as u32,
        0x261D | 0x26F9 | 0x270A..=0x270D | 0x1F385 | 0x1F3C2..=0x1F3C4 | 0x1F3C7
        | 0x1F3CA..=0x1F3CC | 0x1F442..=0x1F443 | 0x1F446..=0x1F450 | 0x1F466..=0x1F478
        | 0x1F47C | 0x1F481..=0x1F483 | 0x1F485..=0x1F487 | 0x1F48F | 0x1F491 | 0x1F4AA
        | 0x1F574..=0x1F575 | 0x1F57A | 0x1F590 | 0x1F595..=0x1F596 | 0x1F645..=0x1F647
        | 0x1F64B..=0x1F64F | 0x1F6A3 | 0x1F6B4..=0x1F6B6 | 0x1F6C0 | 0x1F6CC | 0x1F90C
        | 0x1F90F | 0x1F918..=0x1F91F | 0x1F926 | 0x1F930..=0x1F939 | 0x1F93C..=0x1F93E
        | 0x1F977 | 0x1F9B5..=0x1F9B6 | 0x1F9B8..=0x1F9B9 | 0x1F9BB | 0x1F9CD..=0x1F9CF
        | 0x1F9D1..=0x1F9DD | 0x1FAC3..=0x1FAC5 | 0x1FAF0..=0x1FAF8)
}

/// Approximation of `Extended_Pictographic` covering the blocks emoji are drawn from.
fn is_pictographic(c: char) -> bool {
    matches!(c as u32,
        0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139
        | 0x2194..=0x21AA
        | 0x231A..=0x23FF
        | 0x24C2
        | 0x25AA..=0x27BF
        | 0x2934..=0x2935
        | 0x2B05..=0x2B55
        | 0x3030 | 0x303D | 0x3297 | 0x3299
        | 0x1F000..=0x1FAFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tiny deterministic generator so the crate needs no dev-dependencies.
    fn lcg(seed: &mut u64) -> u64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *seed >> 33
    }

    // Ported from 149165e:test/test_emoji_width.py::test_complex_emoji_occupy_two_cells.
    const COMPLEX_EMOJI: [&str; 9] = [
        "\u{1F468}\u{200D}\u{2695}\u{FE0F}",   // man health worker
        "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}", // woman technologist, skin tone
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}", // family
        "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}",  // rainbow flag
        "\u{1F426}\u{200D}\u{1F525}",          // phoenix
        "\u{1F9D1}\u{200D}\u{1F9D1}\u{200D}\u{1F9D2}\u{200D}\u{1F9D2}", // family of four
        "1\u{FE0F}\u{20E3}",                   // keycap 1
        "\u{1F1E9}\u{1F1EA}",                  // flag DE
        "\u{2764}\u{FE0F}",                    // red heart
    ];

    #[test]
    fn complex_emoji_occupy_two_cells() {
        for emoji in COMPLEX_EMOJI {
            let text = format!("A{emoji}B");
            let cells: Vec<_> = grapheme_cells(&text).collect();
            assert_eq!(cells.len(), 3, "{emoji:?}");
            assert_eq!(cells[1].text, emoji);
            assert_eq!(cells[1].width, 2, "{emoji:?}");
            assert_eq!(cells[2].text, "B");
            assert_eq!(str_width(&text), 4, "{emoji:?}");
        }
    }

    #[test]
    fn text_presentation_emoji_occupies_one_cell() {
        let cells: Vec<_> = grapheme_cells("A\u{2600}B").collect();
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[1].text, "\u{2600}");
        assert_eq!(cells[1].width, 1);
        assert_eq!(grapheme_width("\u{2764}"), 1);
        // Explicit text presentation selector on a wide emoji.
        assert_eq!(grapheme_width("\u{1F600}\u{FE0E}"), 1);
        // The same sun with emoji presentation is wide.
        assert_eq!(grapheme_width("\u{2600}\u{FE0F}"), 2);
    }

    #[test]
    fn single_codepoint_wide_emoji_is_two_cells() {
        assert_eq!(grapheme_width("\u{1FAE8}"), 2); // shaking face
        assert_eq!(grapheme_width("\u{1F600}"), 2);
    }

    #[test]
    fn crlf_is_one_grapheme_of_zero_width() {
        let parts: Vec<_> = graphemes("a\r\nb").collect();
        assert_eq!(parts, ["a", "\r\n", "b"]);
        assert_eq!(grapheme_width("\r\n"), 0);
        assert_eq!(str_width("a\r\nb"), 2);
    }

    #[test]
    fn ascii_fast_path_uses_byte_indexes() {
        let text = "ab\ncd";
        let cells: Vec<_> = grapheme_cells(text).collect();
        assert_eq!(cells.len(), 5);
        assert_eq!(cells[3].text, "c");
        assert_eq!(cells[3].offset, 3);
        assert_eq!(str_width(text), 4); // the newline has no width
        assert_eq!(grapheme_width("\t"), 0);
        assert_eq!(grapheme_width("\u{7F}"), 0);
    }

    #[test]
    fn mixed_lines_segment_per_grapheme() {
        let text = "ab\n\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}\u{E4}\ne\u{301}x";
        let parts: Vec<_> = graphemes(text).collect();
        assert_eq!(parts.len(), 8);
        assert_eq!(parts[3], "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}");
        assert_eq!(parts[6], "e\u{301}");
        assert_eq!(parts[7], "x");
        assert_eq!(grapheme_width("e\u{301}"), 1);
    }

    #[test]
    fn flags_do_not_pair_across_lines() {
        let parts: Vec<_> = graphemes("\u{1F1E6}\u{1F1F7}\n\u{1F1E9}\u{1F1EA}\n").collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(grapheme_width(parts[0]), 2);
        assert_eq!(grapheme_width(parts[2]), 2);
    }

    #[test]
    fn lone_regional_indicators_are_wide() {
        assert_eq!(grapheme_width("\u{1F1E6}"), 2);
        assert_eq!(grapheme_width("\u{1F1E6}\u{200D}"), 2);
        // An odd run pairs from the left and leaves a lone indicator: 🇦🇧 + 🇨.
        let cells: Vec<_> = grapheme_cells("\u{1F1E6}\u{1F1E7}\u{1F1E8}").collect();
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[1].width, 2);
        assert_eq!(str_width("\u{1F1E6} \u{1F1E6}\u{1F1E7}\u{1F1E8}"), 7);
    }

    #[test]
    fn width_may_vary_for_emoji_and_clusters_only() {
        for g in ["a", "\u{E4}", "\u{2500}", "\u{65E5}"] {
            assert!(!width_may_vary(g), "{g:?}");
        }
        for g in [
            "\u{1F1E6}",
            "\u{2764}",
            "\u{1F600}",
            " \u{FE0F}",
            "A\u{200D}",
            "e\u{301}",
        ] {
            assert!(width_may_vary(g), "{g:?}");
        }
    }

    #[test]
    fn stray_skin_tone_modifiers_and_joiners_match_iterm2() {
        // Widths of the printed strings measured in iTerm2 3.7 (cursor position before and after).
        let measured: [(&str, usize); 54] = [
            ("\u{1F3FB}", 2),
            (" \u{1F3FB}", 3),
            ("!\u{1F3FB}", 3),
            ("\u{4E16}\u{1F3FB}", 4),
            ("e\u{301}\u{1F3FB}", 3),
            (" \u{1F3FB}\u{1F3FD}", 5),
            ("\u{1F3FB}\u{1F3FB}", 4),
            ("\u{1F680}\u{1F3FD}", 4),
            ("\u{2764}\u{FE0F}\u{1F3FF}", 4),
            ("\u{2764}\u{1F3FF}", 3),
            ("\u{2600}\u{FE0F}\u{1F3FB}", 4),
            ("\u{1F332}\u{1F3FB}", 4),
            ("\u{1F44D}\u{1F3FB}", 2),
            ("\u{1F44D}\u{1F3FB}\u{1F3FF}", 4),
            ("\u{1F44D}\u{1F3FB}\u{1F3FF}\u{1F3FD}", 6),
            ("\u{1F44D}\u{1F3FB}\u{1F3FF}\u{FE0F}", 4),
            ("\u{1F44D}\u{FE0F}\u{1F3FB}", 2),
            ("\u{1F44D}\u{301}\u{1F3FB}", 4),
            ("\u{1F600}\u{1F3FB}", 4),
            ("\u{270B}\u{1F3FB}", 2),
            ("\u{270B}\u{1F3FB}\u{1F3FB}", 4),
            ("\u{261D}\u{1F3FB}", 2),
            ("\u{261D}\u{FE0E}\u{1F3FB}", 3),
            ("\u{2600}\u{FE0E}\u{1F3FB}", 3),
            ("\u{2764}\u{FE0E}\u{FE0F}\u{1F3FB}", 4),
            ("\u{1F3FB}\u{FE0F}", 2),
            ("1\u{FE0F}\u{20E3}\u{1F3FB}", 4),
            ("\u{1F1FA}\u{1F3FD}", 4),
            ("\u{1F1FA}\u{1F3FD}\u{1F3FD}", 6),
            ("\u{1F1FA}\u{1F1F8}\u{1F3FD}", 6),
            ("\u{1F1FA}\u{1F1F8}\u{FE0F}\u{1F3FD}", 6),
            ("\u{1F1FA}\u{1F1F8}\u{1F3FD}\u{1F3FD}", 8),
            ("\u{1F1FA}\u{200D}\u{1F3FB}", 2),
            ("\u{1F469}\u{1F3FC}\u{1F3FD}\u{200D}\u{1F4BB}", 4),
            ("\u{1F680}\u{1F3FD}\u{200D}\u{1F680}", 4),
            ("\u{1F9D1}\u{1F3FB}\u{200D}\u{1F680}\u{1F3FF}", 2),
            ("\u{1F600}\u{200D}\u{1F600}\u{1F3FB}", 2),
            ("\u{1F680}\u{200D}\u{1F44D}\u{1F3FB}\u{1F3FF}", 2),
            ("\u{1F469}\u{200D}\u{1F4BB}\u{1F3FB}", 2),
            ("\u{1F44D}\u{1F3FB}\u{200D}", 2),
            ("\u{1F600}\u{200D}\u{1F3FB}\u{1F3FB}", 2),
            ("\u{1F3FB}\u{200D}\u{1F3FB}", 2),
            ("\u{1F469}\u{200D}\u{1F3FB}", 2),
            (" \u{1F3FB}\u{200D}\u{1F600}", 5),
            ("a\u{1F3FB}\u{200D}", 3),
            ("!\u{200D}", 1),
            ("!\u{200D}\u{1F3FF}", 1),
            ("!\u{200D}\u{1F3FF}\u{200D}", 1),
            ("a\u{200D}\u{1F3FB}", 1),
            ("!\u{200D}\u{1F600}", 3),
            ("1\u{200D}", 1),
            ("1\u{200D}\u{1F3FD}", 2),
            ("1\u{200D}\u{1F3FD}\u{200D}", 2),
            ("#\u{200D}\u{1F3FB}", 2),
        ];
        for (g, width) in measured {
            assert_eq!(str_width(g), width, "{g:?}");
        }
        let many = format!("\u{1F680}{}", "\u{1F3FD}".repeat(200));
        assert_eq!(grapheme_width(&many), MAX_GRAPHEME_WIDTH);
    }

    #[test]
    fn cjk_is_wide() {
        assert_eq!(str_width("\u{65E5}\u{672C}"), 4);
    }

    #[test]
    fn empty_string_has_no_graphemes() {
        assert_eq!(graphemes("").count(), 0);
        assert_eq!(str_width(""), 0);
        assert_eq!(grapheme_width(""), 0);
    }

    #[test]
    fn graphemes_partition_the_input_and_widths_add_up() {
        let alphabet: Vec<&str> = vec![
            "a",
            " ",
            "\r",
            "\n",
            "\t",
            "\u{E4}",
            "e",
            "\u{301}",
            "\u{200D}",
            "\u{FE0F}",
            "\u{FE0E}",
            "\u{20E3}",
            "1",
            "\u{1F468}",
            "\u{1F3FD}",
            "\u{1F1E9}",
            "\u{1F1EA}",
            "\u{2764}",
            "\u{2600}",
            "\u{65E5}",
            "\u{1F600}",
        ];
        let mut seed = 42;
        for _ in 0..500 {
            let len = (lcg(&mut seed) % 12) as usize;
            let text: String = (0..len)
                .map(|_| alphabet[(lcg(&mut seed) as usize) % alphabet.len()])
                .collect();
            let joined: String = graphemes(&text).collect();
            assert_eq!(joined, text);
            let mut total = 0;
            for cell in grapheme_cells(&text) {
                assert_eq!(&text[cell.offset..cell.offset + cell.text.len()], cell.text);
                total += cell.width;
            }
            assert_eq!(str_width(&text), total, "{text:?}");
        }
    }
}
