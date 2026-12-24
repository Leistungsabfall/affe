//! Text styles, style-string parsing, hierarchical stylesheets and colour quantization.
//!
//! A [`Style`] is a *partial* description: every attribute is optional, where `None` means
//! "inherit from whatever is below" and `Some(false)` is an explicit unset (`noitalic`). Styles
//! are layered with [`Style::merge`], where the right-hand side wins.
//!
//! Style strings use the same grammar Affe's Python implementation used, for example
//! `"#ccc bg:#333 bold noitalic"`:
//!
//! - colours: `#rgb`, `#rrggbb`, `ansired`-style names, or `default`; plain colours and `fg:`
//!   colours set the foreground, `bg:` colours set the background
//! - attributes: `bold`, `italic`, `underline`, `reverse`, and their `no…` counterparts
//! - ignored for compatibility: `roman`, `sans`, `mono`, `border:…` and `[bracketed]` tokens

use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// A terminal colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    /// The terminal's default foreground or background colour.
    Default,
    /// An entry of the 256-colour palette (0–15 are the ANSI colours).
    Indexed(u8),
    /// A 24-bit colour.
    Rgb(u8, u8, u8),
}

impl Color {
    /// Parses `#rgb`, `#rrggbb`, an `ansi…` colour name or `default`.
    pub fn parse(text: &str) -> Result<Color, StyleParseError> {
        let err = || StyleParseError {
            token: text.to_owned(),
        };
        if text == "default" || text == "ansidefault" {
            return Ok(Color::Default);
        }
        if let Some(hex) = text.strip_prefix('#') {
            return parse_hex(hex).ok_or_else(err);
        }
        ANSI_NAMES
            .iter()
            .position(|name| *name == text)
            .map(|i| Color::Indexed(i as u8))
            .ok_or_else(err)
    }

    /// Reduces the colour so that it can be shown at `depth`. Only [`Color::Rgb`] is affected:
    /// at [`ColorDepth::Ansi256`] it becomes the nearest [`Color::Indexed`].
    pub fn quantize(self, depth: ColorDepth) -> Color {
        match (self, depth) {
            (Color::Rgb(r, g, b), ColorDepth::Ansi256) => Color::Indexed(rgb_to_ansi256(r, g, b)),
            (color, _) => color,
        }
    }
}

/// Palette indexes 0–15, in order, as named by `ansi…` colour names.
const ANSI_NAMES: [&str; 16] = [
    "ansiblack",
    "ansired",
    "ansigreen",
    "ansiyellow",
    "ansiblue",
    "ansimagenta",
    "ansicyan",
    "ansigray",
    "ansibrightblack",
    "ansibrightred",
    "ansibrightgreen",
    "ansibrightyellow",
    "ansibrightblue",
    "ansibrightmagenta",
    "ansibrightcyan",
    "ansiwhite",
];

fn parse_hex(hex: &str) -> Option<Color> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok();
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    match hex.len() {
        // `#f5e` expands to `#ff55ee`.
        3 => Some(Color::Rgb(digit(0)? * 17, digit(1)? * 17, digit(2)? * 17)),
        6 => Some(Color::Rgb(pair(0)?, pair(2)?, pair(4)?)),
        _ => None,
    }
}

/// How many colours the terminal can display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDepth {
    /// 24-bit "true colour".
    TrueColor,
    /// The xterm 256-colour palette.
    Ansi256,
}

impl ColorDepth {
    /// Derives the colour depth from the value of the `COLORTERM` environment variable
    /// (`truecolor` or `24bit`, case-insensitive, mean 24-bit; anything else means 256 colours).
    pub fn from_colorterm(value: Option<&str>) -> ColorDepth {
        match value {
            Some(v) if v.eq_ignore_ascii_case("truecolor") || v.eq_ignore_ascii_case("24bit") => {
                ColorDepth::TrueColor
            }
            _ => ColorDepth::Ansi256,
        }
    }

    /// Reads `COLORTERM` from the process environment and applies [`ColorDepth::from_colorterm`].
    pub fn detect() -> ColorDepth {
        ColorDepth::from_colorterm(std::env::var("COLORTERM").ok().as_deref())
    }
}

/// Channel values of the six levels of the xterm 6×6×6 colour cube (indexes 16–231).
const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Returns the xterm-256 palette index (16–255) closest to an RGB colour, choosing between the
/// 6×6×6 colour cube and the 24-step grey ramp (indexes 232–255).
pub fn rgb_to_ansi256(r: u8, g: u8, b: u8) -> u8 {
    let nearest_level = |v: u8| {
        (0..CUBE_LEVELS.len())
            .min_by_key(|&i| i32::from(v).abs_diff(i32::from(CUBE_LEVELS[i])))
            .unwrap_or(0)
    };
    let (ri, gi, bi) = (nearest_level(r), nearest_level(g), nearest_level(b));
    let cube = (CUBE_LEVELS[ri], CUBE_LEVELS[gi], CUBE_LEVELS[bi]);

    let average = (i32::from(r) + i32::from(g) + i32::from(b)) / 3;
    let grey_step = ((average - 8 + 5) / 10).clamp(0, 23);
    let grey_level = (8 + 10 * grey_step) as u8;

    let distance = |(cr, cg, cb): (u8, u8, u8)| {
        let d = |a: u8, b: u8| i32::from(a.abs_diff(b)).pow(2);
        d(r, cr) + d(g, cg) + d(b, cb)
    };
    if distance((grey_level, grey_level, grey_level)) < distance(cube) {
        232 + grey_step as u8
    } else {
        (16 + 36 * ri + 6 * gi + bi) as u8
    }
}

/// An error produced when a style string contains an unrecognised token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleParseError {
    /// The offending token.
    pub token: String,
}

impl fmt::Display for StyleParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid style token {:?}", self.token)
    }
}

impl Error for StyleParseError {}

/// A partial text style. `None` attributes are inherited when styles are merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Style {
    /// Foreground colour.
    pub fg: Option<Color>,
    /// Background colour.
    pub bg: Option<Color>,
    /// Bold weight.
    pub bold: Option<bool>,
    /// Italic slant.
    pub italic: Option<bool>,
    /// Swapped foreground and background.
    pub reverse: Option<bool>,
    /// Underline.
    pub underline: Option<bool>,
}

impl Style {
    /// A style that sets nothing.
    pub const fn new() -> Style {
        Style {
            fg: None,
            bg: None,
            bold: None,
            italic: None,
            reverse: None,
            underline: None,
        }
    }

    /// Returns this style with the foreground colour set.
    pub const fn with_fg(mut self, color: Color) -> Style {
        self.fg = Some(color);
        self
    }

    /// Returns this style with the background colour set.
    pub const fn with_bg(mut self, color: Color) -> Style {
        self.bg = Some(color);
        self
    }

    /// Returns this style with bold set or unset.
    pub const fn with_bold(mut self, on: bool) -> Style {
        self.bold = Some(on);
        self
    }

    /// Returns this style with italic set or unset.
    pub const fn with_italic(mut self, on: bool) -> Style {
        self.italic = Some(on);
        self
    }

    /// Returns this style with reverse video set or unset.
    pub const fn with_reverse(mut self, on: bool) -> Style {
        self.reverse = Some(on);
        self
    }

    /// Returns this style with underline set or unset.
    pub const fn with_underline(mut self, on: bool) -> Style {
        self.underline = Some(on);
        self
    }

    /// Layers `other` on top of `self`: every attribute that `other` sets overrides this one.
    #[must_use]
    pub fn merge(self, other: Style) -> Style {
        Style {
            fg: other.fg.or(self.fg),
            bg: other.bg.or(self.bg),
            bold: other.bold.or(self.bold),
            italic: other.italic.or(self.italic),
            reverse: other.reverse.or(self.reverse),
            underline: other.underline.or(self.underline),
        }
    }

    /// Parses a style string such as `"#ccc bg:#333 bold noitalic"`. Later tokens override
    /// earlier ones. An empty string yields an empty style.
    pub fn parse(text: &str) -> Result<Style, StyleParseError> {
        let mut style = Style::new();
        for token in text.split_whitespace() {
            match token {
                "bold" => style.bold = Some(true),
                "nobold" => style.bold = Some(false),
                "italic" => style.italic = Some(true),
                "noitalic" => style.italic = Some(false),
                "underline" => style.underline = Some(true),
                "nounderline" => style.underline = Some(false),
                "reverse" => style.reverse = Some(true),
                "noreverse" => style.reverse = Some(false),
                "roman" | "sans" | "mono" => {}
                t if t.starts_with("border:") || (t.starts_with('[') && t.ends_with(']')) => {}
                t => {
                    if let Some(color) = t.strip_prefix("bg:") {
                        style.bg = Some(Color::parse(color)?);
                    } else {
                        style.fg = Some(Color::parse(t.strip_prefix("fg:").unwrap_or(t))?);
                    }
                }
            }
        }
        Ok(style)
    }

    /// Reduces the style's colours so that they can be shown at `depth`.
    #[must_use]
    pub fn quantize(self, depth: ColorDepth) -> Style {
        Style {
            fg: self.fg.map(|c| c.quantize(depth)),
            bg: self.bg.map(|c| c.quantize(depth)),
            ..self
        }
    }
}

impl FromStr for Style {
    type Err = StyleParseError;

    fn from_str(s: &str) -> Result<Style, StyleParseError> {
        Style::parse(s)
    }
}

#[derive(Debug, Clone)]
struct Rule {
    /// Sorted, deduplicated class names; the rule applies once all of them are active.
    names: Vec<String>,
    style: Style,
}

/// An ordered set of style rules addressed by class name.
///
/// A rule is keyed by one or more class names (`"search.current"`, or `"menu menu-bar.item"` for
/// a rule that only applies when both classes are present). Class names are hierarchical: asking
/// for `search.current` also applies the rules for `search`, so a more specific class only needs
/// to define what differs. Rules defined later override earlier ones, and the rule with the empty
/// key (`""`) is the base style applied to everything.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    rules: Vec<Rule>,
}

impl Stylesheet {
    /// Creates an empty stylesheet.
    pub fn new() -> Stylesheet {
        Stylesheet::default()
    }

    /// Builds a stylesheet from `(class names, style string)` pairs, in override order.
    pub fn from_rules<'a, I>(rules: I) -> Result<Stylesheet, StyleParseError>
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let mut sheet = Stylesheet::new();
        for (classes, style) in rules {
            sheet.add_rule(classes, style)?;
        }
        Ok(sheet)
    }

    /// Appends a rule. `classes` is a whitespace-separated list of class names (possibly empty).
    pub fn add_rule(&mut self, classes: &str, style: &str) -> Result<(), StyleParseError> {
        let style = Style::parse(style)?;
        let mut names: Vec<String> = classes.split_whitespace().map(str::to_lowercase).collect();
        names.sort();
        names.dedup();
        self.rules.push(Rule { names, style });
        Ok(())
    }

    /// Resolves a style string that mixes class references and inline styles, for example
    /// `"class:search.current bold"`. Class lists may be comma-separated (`class:a,b`).
    ///
    /// Parts are applied left to right, so later parts win. Inline parts that fail to parse are
    /// ignored. The empty-key base rules always apply first.
    pub fn resolve(&self, style_str: &str) -> Style {
        let mut result = Style::new();
        for rule in self.rules.iter().filter(|r| r.names.is_empty()) {
            result = result.merge(rule.style);
        }
        self.resolve_onto(result, style_str)
    }

    /// Like [`resolve`](Self::resolve) but without the base rule: only what the named classes and
    /// inline parts set, everything else stays `None`. This is a style to *layer* over cells that
    /// already have a style (prompt_toolkit concatenates style strings, so a class that sets no
    /// background leaves the background below it alone).
    pub fn resolve_overlay(&self, style_str: &str) -> Style {
        self.resolve_onto(Style::new(), style_str)
    }

    fn resolve_onto(&self, mut result: Style, style_str: &str) -> Style {
        let mut active: Vec<String> = Vec::new();
        for part in style_str.split_whitespace() {
            let Some(list) = part.strip_prefix("class:") else {
                if let Ok(inline) = Style::parse(part) {
                    result = result.merge(inline);
                }
                continue;
            };
            for class in list.split(',').filter(|c| !c.is_empty()) {
                for name in expand_class(class) {
                    for rule in &self.rules {
                        let applies = rule.names.contains(&name)
                            && rule.names.iter().all(|n| *n == name || active.contains(n));
                        if applies {
                            result = result.merge(rule.style);
                        }
                    }
                    if !active.contains(&name) {
                        active.push(name);
                    }
                }
            }
        }
        result
    }

    /// Resolves a single class (for example `"search.current"`) with no inline parts.
    pub fn style_for_class(&self, class: &str) -> Style {
        self.resolve(&format!("class:{class}"))
    }
}

/// Expands `a.b.c` into `["a", "a.b", "a.b.c"]`, lower-cased.
fn expand_class(class: &str) -> Vec<String> {
    let lower = class.to_lowercase();
    let mut out = Vec::new();
    for (i, ch) in lower.char_indices() {
        if ch == '.' {
            out.push(lower[..i].to_owned());
        }
    }
    out.push(lower);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color::Rgb(r, g, b)
    }

    #[test]
    fn parses_realistic_style_strings() {
        let s = Style::parse("#ccc bg:#333").unwrap();
        assert_eq!(
            s,
            Style::new()
                .with_fg(rgb(0xcc, 0xcc, 0xcc))
                .with_bg(rgb(0x33, 0x33, 0x33))
        );

        let s = Style::parse("#fff bold").unwrap();
        assert_eq!(s, Style::new().with_fg(rgb(255, 255, 255)).with_bold(true));

        let s = Style::parse("#444 bg:#888").unwrap();
        assert_eq!(s.fg, Some(rgb(0x44, 0x44, 0x44)));
        assert_eq!(s.bg, Some(rgb(0x88, 0x88, 0x88)));

        let s = Style::parse("#ccc bg:#333 bold noitalic").unwrap();
        assert_eq!(s.bold, Some(true));
        assert_eq!(s.italic, Some(false));
        assert_eq!(s.underline, None);
    }

    #[test]
    fn short_hex_expands_and_is_case_insensitive() {
        assert_eq!(Color::parse("#f5e"), Ok(rgb(0xff, 0x55, 0xee)));
        assert_eq!(Color::parse("#EE0"), Ok(rgb(0xee, 0xee, 0x00)));
        assert_eq!(Color::parse("#A1b2C3"), Ok(rgb(0xa1, 0xb2, 0xc3)));
    }

    #[test]
    fn parses_names_prefixes_and_ignored_tokens() {
        assert_eq!(Color::parse("ansired"), Ok(Color::Indexed(1)));
        assert_eq!(Color::parse("ansiwhite"), Ok(Color::Indexed(15)));
        assert_eq!(Color::parse("default"), Ok(Color::Default));
        let s =
            Style::parse("fg:#111 bg:ansiblue underline reverse roman border:#000 [transparent]")
                .unwrap();
        assert_eq!(s.fg, Some(rgb(0x11, 0x11, 0x11)));
        assert_eq!(s.bg, Some(Color::Indexed(4)));
        assert_eq!(s.underline, Some(true));
        assert_eq!(s.reverse, Some(true));
        assert_eq!("bold".parse::<Style>(), Ok(Style::new().with_bold(true)));
    }

    #[test]
    fn later_tokens_override_earlier_ones() {
        let s = Style::parse("bold nobold #111 #222").unwrap();
        assert_eq!(s.bold, Some(false));
        assert_eq!(s.fg, Some(rgb(0x22, 0x22, 0x22)));
        assert_eq!(Style::parse("").unwrap(), Style::new());
    }

    #[test]
    fn rejects_invalid_tokens() {
        for bad in ["#12", "#gggggg", "bg:", "wibble", "#1234567"] {
            let err = Style::parse(bad).unwrap_err();
            assert!(bad.contains(&err.token) || err.token.is_empty(), "{bad}");
        }
        assert!(
            Style::parse("bold wibble")
                .unwrap_err()
                .to_string()
                .contains("wibble")
        );
    }

    #[test]
    fn merge_overrides_only_set_attributes() {
        let base = Style::parse("#ccc bg:#333 bold").unwrap();
        let top = Style::parse("#fff nobold italic").unwrap();
        let merged = base.merge(top);
        assert_eq!(merged.fg, Some(rgb(255, 255, 255)));
        assert_eq!(merged.bg, Some(rgb(0x33, 0x33, 0x33)));
        assert_eq!(merged.bold, Some(false));
        assert_eq!(merged.italic, Some(true));
        assert_eq!(base.merge(Style::new()), base);
        assert_eq!(Style::new().merge(base), base);
    }

    #[test]
    fn quantizes_to_nearest_256_colour() {
        assert_eq!(rgb_to_ansi256(0, 0, 0), 16);
        assert_eq!(rgb_to_ansi256(255, 255, 255), 231);
        assert_eq!(rgb_to_ansi256(255, 0, 0), 196);
        assert_eq!(rgb_to_ansi256(0, 255, 0), 46);
        assert_eq!(rgb_to_ansi256(0, 0, 255), 21);
        // Mid greys prefer the grey ramp: 0x33 is closest to ramp value 48 (index 236).
        assert_eq!(rgb_to_ansi256(0x33, 0x33, 0x33), 236);
        assert_eq!(rgb_to_ansi256(0xcc, 0xcc, 0xcc), 252);
        // A saturated colour stays in the cube: #ff2 -> (255, 255, 0).
        assert_eq!(rgb_to_ansi256(0xff, 0xff, 0x22), 226);
    }

    #[test]
    fn quantization_is_exact_on_palette_colours() {
        for index in 16..=255u8 {
            let (r, g, b) = if index >= 232 {
                let v = 8 + 10 * (index - 232);
                (v, v, v)
            } else {
                let i = usize::from(index - 16);
                (
                    CUBE_LEVELS[i / 36],
                    CUBE_LEVELS[(i / 6) % 6],
                    CUBE_LEVELS[i % 6],
                )
            };
            assert_eq!(rgb_to_ansi256(r, g, b), index);
        }
    }

    #[test]
    fn quantize_style_only_touches_rgb_colours() {
        let s = Style::new()
            .with_fg(rgb(255, 0, 0))
            .with_bg(Color::Indexed(4))
            .with_bold(true);
        assert_eq!(s.quantize(ColorDepth::TrueColor), s);
        let q = s.quantize(ColorDepth::Ansi256);
        assert_eq!(q.fg, Some(Color::Indexed(196)));
        assert_eq!(q.bg, Some(Color::Indexed(4)));
        assert_eq!(q.bold, Some(true));
    }

    #[test]
    fn colour_depth_from_colorterm() {
        assert_eq!(
            ColorDepth::from_colorterm(Some("truecolor")),
            ColorDepth::TrueColor
        );
        assert_eq!(
            ColorDepth::from_colorterm(Some("24bit")),
            ColorDepth::TrueColor
        );
        assert_eq!(
            ColorDepth::from_colorterm(Some("TrueColor")),
            ColorDepth::TrueColor
        );
        assert_eq!(ColorDepth::from_colorterm(Some("yes")), ColorDepth::Ansi256);
        assert_eq!(ColorDepth::from_colorterm(Some("")), ColorDepth::Ansi256);
        assert_eq!(ColorDepth::from_colorterm(None), ColorDepth::Ansi256);
    }

    fn dark_sheet() -> Stylesheet {
        Stylesheet::from_rules([
            ("", "#ccc bg:#333"),
            ("statusbar", "bg:#444"),
            ("menu-bar", "#ccc bg:#333"),
            ("menu-bar.selected-item", "#fff bg:#666"),
            ("menu menu-bar.selected-item", "#fff bg:#333"),
            ("menu", "#fff bg:#666"),
            ("search", "#222 bg:#ff2"),
            ("search.current", "bg:#f92"),
        ])
        .unwrap()
    }

    #[test]
    fn base_rule_applies_to_everything() {
        let sheet = dark_sheet();
        let base = Style::new()
            .with_fg(rgb(0xcc, 0xcc, 0xcc))
            .with_bg(rgb(0x33, 0x33, 0x33));
        assert_eq!(sheet.resolve(""), base);
        assert_eq!(sheet.resolve("class:unknown"), base);
        assert_eq!(
            sheet.style_for_class("statusbar").bg,
            Some(rgb(0x44, 0x44, 0x44))
        );
        assert_eq!(sheet.style_for_class("statusbar").fg, base.fg);
    }

    #[test]
    fn hierarchical_class_falls_back_to_parent() {
        let sheet = dark_sheet();
        let current = sheet.style_for_class("search.current");
        assert_eq!(current.fg, Some(rgb(0x22, 0x22, 0x22))); // inherited from `search`
        assert_eq!(current.bg, Some(rgb(0xff, 0x99, 0x22))); // overridden by `search.current`
        let parent = sheet.style_for_class("search");
        assert_eq!(parent.bg, Some(rgb(0xff, 0xff, 0x22)));
        // A missing leaf still gets its ancestors' styling.
        assert_eq!(sheet.style_for_class("search.other"), parent);
        assert_eq!(sheet.style_for_class("SEARCH.Current"), current);
    }

    #[test]
    fn multi_class_rules_need_all_classes_and_later_rules_win() {
        let sheet = dark_sheet();
        let alone = sheet.resolve("class:menu-bar.selected-item");
        assert_eq!(alone.bg, Some(rgb(0x66, 0x66, 0x66)));
        let nested = sheet.resolve("class:menu class:menu-bar.selected-item");
        assert_eq!(nested.bg, Some(rgb(0x33, 0x33, 0x33)));
        let comma = sheet.resolve("class:menu,menu-bar.selected-item");
        assert_eq!(comma, nested);
    }

    #[test]
    fn inline_styles_override_classes_in_order() {
        let sheet = dark_sheet();
        let s = sheet.resolve("class:search bold bg:#000");
        assert_eq!(s.bold, Some(true));
        assert_eq!(s.bg, Some(rgb(0, 0, 0)));
        assert_eq!(s.fg, Some(rgb(0x22, 0x22, 0x22)));
        // Class after inline wins over the earlier inline background.
        let s = sheet.resolve("bg:#000 class:search");
        assert_eq!(s.bg, Some(rgb(0xff, 0xff, 0x22)));
    }

    #[test]
    fn overlay_resolution_skips_the_base_rule() {
        let sheet = dark_sheet();
        let overlay = sheet.resolve_overlay("class:search");
        assert_eq!(overlay.fg, Some(rgb(0x22, 0x22, 0x22)));
        assert_eq!(overlay.bg, Some(rgb(0xff, 0xff, 0x22)));
        // Nothing but the class is in it, and unknown classes are empty.
        assert_eq!(sheet.resolve_overlay(""), Style::new());
        assert_eq!(sheet.resolve_overlay("class:nothing"), Style::new());
        // Layered over the base it gives what `resolve` gives.
        let base = sheet.resolve("");
        assert_eq!(base.merge(overlay), sheet.resolve("class:search"));
        assert_eq!(sheet.resolve_overlay("bold").bold, Some(true));
    }

    #[test]
    fn invalid_rule_is_an_error() {
        assert!(Stylesheet::from_rules([("a", "nonsense")]).is_err());
    }
}
