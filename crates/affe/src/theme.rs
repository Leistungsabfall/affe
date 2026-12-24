//! Affe's stylesheet: `149165e:src/styles/dark.py` and `149165e:src/styles/common.py` of the Python editor on top
//! of igel's [`default_stylesheet`], which already carries the widget classes (dialogs, menus,
//! find toolbar, scrollbar, completion menu, `selected`, …).
//!
//! Rules for features that arrive in later tasks (git margins, line numbers, overlays, find
//! highlights) are listed here already so that each task only has to use the class.

use igel::Stylesheet;
use igel::widgets::default_stylesheet;

/// Rules of `149165e:src/styles/dark.py` / `149165e:src/styles/common.py` that the igel default does not define.
const AFFE_RULES: &[(&str, &str)] = &[
    // Status bars (both use the same style; `[READ-ONLY]` adds `read-only-indicator`).
    ("statusbar", "bg:#444"),
    ("read-only-indicator", "bold"),
    ("git-branch", "#0ff"),
    ("git-modified-indicator", "#f00"),
    // Margins.
    ("git-info-margin", "bg:#444"),
    ("git-info-margin-active", "bg:#2ae"),
    ("line-number", "bg:#444"),
    ("current-line-number", "#444 bg:#888"),
    ("git-added", "#0b0"),
    ("git-modified", "#ea0"),
    ("git-deleted", "#c00"),
    // Overlays.
    ("control-character", "#fff bold"),
    ("leading-whitespace", "#777"),
    ("trailing-whitespace", "#777"),
    ("multiple-whitespace", "#777"),
    ("tab", "#777"),
    ("matching-bracket.cursor", "#fd0 bg:#333 bold"),
    ("matching-bracket.other", "#fd0 bg:#333 bold"),
    ("word-under-cursor", "#6f6"),
    ("todo-comment", "#444 bg:#EE0"),
    // Find.
    ("search", "#222 bg:#ff2"),
    ("search.current", "#222 bg:#f92"),
];

/// The stylesheet of the editor.
pub fn affe_stylesheet() -> Stylesheet {
    let mut sheet = default_stylesheet();
    for (classes, style) in AFFE_RULES {
        sheet
            .add_rule(classes, style)
            .expect("the Affe stylesheet is valid");
    }
    sheet
}

#[cfg(test)]
mod tests {
    use super::*;
    use igel::Color;

    #[test]
    fn base_and_statusbar_styles_match_the_python_theme() {
        let sheet = affe_stylesheet();
        let base = sheet.resolve("");
        assert_eq!(base.fg, Some(Color::Rgb(0xcc, 0xcc, 0xcc)));
        assert_eq!(base.bg, Some(Color::Rgb(0x33, 0x33, 0x33)));
        let bar = sheet.resolve("class:statusbar");
        assert_eq!(bar.fg, base.fg);
        assert_eq!(bar.bg, Some(Color::Rgb(0x44, 0x44, 0x44)));
        let read_only = sheet.resolve("class:statusbar class:read-only-indicator");
        assert_eq!(read_only.bold, Some(true));
        assert_eq!(read_only.bg, bar.bg);
    }

    #[test]
    fn selection_is_reverse_video() {
        assert_eq!(
            affe_stylesheet().resolve("class:selected").reverse,
            Some(true)
        );
    }

    #[test]
    fn overlay_classes_have_the_python_theme_values() {
        let sheet = affe_stylesheet();
        let rgb = |r, g, b| Some(Color::Rgb(r, g, b));
        let base_bg = rgb(0x33, 0x33, 0x33);
        // (class, foreground, background, bold)
        let cases = [
            ("leading-whitespace", rgb(0x77, 0x77, 0x77), base_bg, None),
            ("trailing-whitespace", rgb(0x77, 0x77, 0x77), base_bg, None),
            ("multiple-whitespace", rgb(0x77, 0x77, 0x77), base_bg, None),
            ("tab", rgb(0x77, 0x77, 0x77), base_bg, None),
            ("word-under-cursor", rgb(0x66, 0xff, 0x66), base_bg, None),
            (
                "matching-bracket.cursor",
                rgb(0xff, 0xdd, 0x00),
                base_bg,
                Some(true),
            ),
            (
                "matching-bracket.other",
                rgb(0xff, 0xdd, 0x00),
                base_bg,
                Some(true),
            ),
            (
                "todo-comment",
                rgb(0x44, 0x44, 0x44),
                rgb(0xee, 0xee, 0),
                None,
            ),
            (
                "control-character",
                rgb(0xff, 0xff, 0xff),
                base_bg,
                Some(true),
            ),
            ("search", rgb(0x22, 0x22, 0x22), rgb(0xff, 0xff, 0x22), None),
            (
                "search.current",
                rgb(0x22, 0x22, 0x22),
                rgb(0xff, 0x99, 0x22),
                None,
            ),
        ];
        for (class, fg, bg, bold) in cases {
            let style = sheet.style_for_class(class);
            assert_eq!((style.fg, style.bg, style.bold), (fg, bg, bold), "{class}");
        }
    }

    #[test]
    fn overlay_resolution_leaves_out_what_a_class_does_not_set() {
        let sheet = affe_stylesheet();
        // No base colours: the word style only has a foreground, so it keeps the background
        // below it; the todo style sets both.
        let word = sheet.resolve_overlay("class:word-under-cursor");
        assert_eq!(
            (word.fg, word.bg),
            (Some(Color::Rgb(0x66, 0xff, 0x66)), None)
        );
        let todo = sheet.resolve_overlay("class:todo-comment");
        assert_eq!(todo.bg, Some(Color::Rgb(0xee, 0xee, 0x00)));
        assert_eq!(sheet.resolve_overlay("class:selected").fg, None);
        assert_eq!(sheet.resolve_overlay("class:selected").reverse, Some(true));
        assert_eq!(sheet.resolve_overlay("class:unknown"), igel::Style::new());
    }
}
