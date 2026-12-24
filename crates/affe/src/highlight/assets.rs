//! The embedded syntax set and theme (Requirements 1.1–1.4, 6.1).
//!
//! The syntax set is the dump produced by `build.rs` (two-face's bat syntaxes + `syntaxes/`),
//! loaded lazily and only once. The dump is *uncompressed*: measured with `syntect` 5.3.0 (release
//! build, Apple silicon), deserialising it takes about 0.6 ms against about 8 ms for the zlib
//! dump, which is only about 10 % smaller (the per-syntax contexts inside are already compressed
//! and are deserialised lazily, on first use of a syntax; regexes compile lazily too). The theme
//! loads in about 0.15 ms.

use std::sync::OnceLock;

use syntect::dumps::from_uncompressed_data;
use syntect::highlighting::Theme;
use syntect::parsing::SyntaxSet;
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};

/// The theme used for syntax highlighting: bat's "Monokai Extended" (Requirement 6.1).
pub const THEME: EmbeddedThemeName = EmbeddedThemeName::MonokaiExtended;

static SYNTAXES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/syntaxes.bin"));

/// The syntax set (with newlines), loaded on first use.
pub fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(|| from_uncompressed_data(SYNTAXES).expect("the embedded syntax dump is valid"))
}

/// The Monokai Extended theme, loaded on first use.
pub fn theme() -> &'static Theme {
    static THEMES: OnceLock<EmbeddedLazyThemeSet> = OnceLock::new();
    THEMES.get_or_init(two_face::theme::extra).get(THEME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_load_and_contain_the_vendored_syntax() {
        let set = syntaxes();
        let twc = set
            .find_syntax_by_name("TextWithComment")
            .expect("TextWithComment is embedded");
        assert!(twc.hidden, "TextWithComment is a hidden fallback syntax");
        assert!(set.find_syntax_by_name("Plain Text").is_some());
        // Monokai Extended: a theme with a foreground colour set.
        assert!(theme().settings.foreground.is_some());
    }

    /// Hidden syntaxes must never be found by file name, extension or first line.
    #[test]
    fn text_with_comment_is_not_found_by_lookups() {
        let set = syntaxes();
        for ext in ["txt", "text", "TextWithComment", "comments"] {
            if let Some(found) = set.find_syntax_by_extension(ext) {
                assert_ne!(found.name, "TextWithComment");
            }
        }
    }
}
