//! Affe's key model and the normalization of crossterm key events into it.
//!
//! A [`Key`] is a [`KeyCode`] plus [`Modifiers`]. Normalization makes every physical key press have
//! exactly one representation, so key bindings can be matched with a plain `==`:
//!
//! | Physical key | Canonical [`Key`] |
//! |---|---|
//! | `a`, `A` (Shift folded in), `!` | `Char('a')`, `Char('A')`, `Char('!')` with no modifiers |
//! | Ctrl+Space (NUL byte) | `Ctrl+Char(' ')` |
//! | Ctrl+/ (`0x1f`), Ctrl+7, Ctrl+_ | `Ctrl+Char('/')` |
//! | Ctrl+A … Ctrl+Z | `Ctrl+Char('a')` … `Ctrl+Char('z')` |
//! | Shift+Tab | [`KeyCode::BackTab`] with no modifiers |
//! | Home/End/PageUp/PageDown, with Ctrl and/or Shift | the code with `CTRL`/`SHIFT` |
//! | Alt+Home/End/PageUp/PageDown | no key at all (`None`) |
//! | F1 … F24 | [`KeyCode::F`] |
//!
//! # What terminals really send
//!
//! The mapping below was checked against the crossterm 0.29 parser (`event/sys/unix/parse.rs`),
//! which Igel uses without the kitty keyboard protocol:
//!
//! - NUL (`0x00`, Ctrl+Space) is reported as `Char(' ')` + `CONTROL`.
//! - `0x1c`..=`0x1f` are reported as `Char('4')`..=`Char('7')` + `CONTROL`. A terminal sends `0x1f`
//!   for Ctrl+/, Ctrl+_ and Ctrl+7 alike, so all three arrive as Ctrl+`7`; with the kitty protocol
//!   they would arrive as Ctrl+`/`, Ctrl+`_` (or Ctrl+Shift+`-`) and Ctrl+`7`. All of them become
//!   `Ctrl+Char('/')`.
//! - Ctrl/Shift/Alt + Home/End/PageUp/PageDown come as xterm modified-key sequences
//!   (`ESC [ 1 ; 5 H`, `ESC [ 5 ; 2 ~`, …) and are parsed into the plain code plus modifiers.
//! - Shift+Tab (`ESC [ Z`) is `BackTab` + `SHIFT`.
//! - Alt+x (`ESC x`) is `Char('x')` + `ALT`.
//! - The numpad Ctrl+/ sequences Python's Affe special-cased (`ESC [ 1 ; 5 o`, `ESC O 5 o`) are
//!   *not* parsed by crossterm (it discards them), so they produce no event.
//!
//! Key release events (only reported with the kitty protocol) are dropped; press and repeat are
//! both delivered as a press. Keys that carry Super/Hyper/Meta are dropped as well.

use std::fmt;
use std::ops::{BitOr, BitOrAssign};

use crossterm::event as ct;

/// The modifier keys held during a key or mouse event: a small set of Shift, Ctrl and Alt.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers(u8);

impl Modifiers {
    /// No modifiers.
    pub const NONE: Modifiers = Modifiers(0);
    /// Shift.
    pub const SHIFT: Modifiers = Modifiers(1);
    /// Control.
    pub const CTRL: Modifiers = Modifiers(2);
    /// Alt (Option on macOS).
    pub const ALT: Modifiers = Modifiers(4);

    /// Whether no modifier is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every modifier in `other` is set.
    pub const fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    /// The modifiers of `self` without those in `other`.
    pub const fn without(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 & !other.0)
    }

    /// Converts crossterm modifiers, ignoring Super/Hyper/Meta.
    pub fn from_crossterm(m: ct::KeyModifiers) -> Modifiers {
        let mut out = Modifiers::NONE;
        if m.contains(ct::KeyModifiers::SHIFT) {
            out |= Modifiers::SHIFT;
        }
        if m.contains(ct::KeyModifiers::CONTROL) {
            out |= Modifiers::CTRL;
        }
        if m.contains(ct::KeyModifiers::ALT) {
            out |= Modifiers::ALT;
        }
        out
    }
}

impl BitOr for Modifiers {
    type Output = Modifiers;

    fn bitor(self, rhs: Modifiers) -> Modifiers {
        Modifiers(self.0 | rhs.0)
    }
}

impl BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, rhs: Modifiers) {
        self.0 |= rhs.0;
    }
}

impl fmt::Debug for Modifiers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (flag, name) in [
            (Modifiers::CTRL, "CTRL"),
            (Modifiers::ALT, "ALT"),
            (Modifiers::SHIFT, "SHIFT"),
        ] {
            if self.contains(flag) {
                if !first {
                    f.write_str("|")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        if first {
            f.write_str("NONE")?;
        }
        Ok(())
    }
}

/// What a key press is, independent of modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    /// A character. Shift is already folded in (`'A'`, `'!'`); with Ctrl letters are lower case.
    Char(char),
    /// Enter / Return.
    Enter,
    /// Tab.
    Tab,
    /// Shift+Tab. Its [`Key`] carries no `SHIFT` modifier: the shift is part of the code.
    BackTab,
    /// Backspace.
    Backspace,
    /// Forward delete.
    Delete,
    /// Insert.
    Insert,
    /// Escape.
    Esc,
    /// Cursor left.
    Left,
    /// Cursor right.
    Right,
    /// Cursor up.
    Up,
    /// Cursor down.
    Down,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// A function key, `F(1)` ..= `F(24)`.
    F(u8),
}

/// A normalized key press: a [`KeyCode`] and the held [`Modifiers`].
///
/// See the [module documentation](self) for the canonical forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    /// The key.
    pub code: KeyCode,
    /// The held modifiers.
    pub mods: Modifiers,
}

impl Key {
    /// A key with explicit modifiers (not normalized).
    pub const fn new(code: KeyCode, mods: Modifiers) -> Key {
        Key { code, mods }
    }

    /// A key without modifiers.
    pub const fn plain(code: KeyCode) -> Key {
        Key::new(code, Modifiers::NONE)
    }

    /// A printable character without modifiers.
    pub const fn char(c: char) -> Key {
        Key::plain(KeyCode::Char(c))
    }

    /// A key with Ctrl held.
    pub const fn ctrl(code: KeyCode) -> Key {
        Key::new(code, Modifiers::CTRL)
    }

    /// A key with Shift held.
    pub const fn shift(code: KeyCode) -> Key {
        Key::new(code, Modifiers::SHIFT)
    }

    /// A key with Alt held.
    pub const fn alt(code: KeyCode) -> Key {
        Key::new(code, Modifiers::ALT)
    }

    /// The character typed, if this is an unmodified printable character or one with only Shift
    /// (already folded in, so this is the case for every ordinary typed character). Alt and Ctrl
    /// combinations are not text.
    pub fn text(&self) -> Option<char> {
        match self.code {
            KeyCode::Char(c)
                if !self.mods.contains(Modifiers::CTRL)
                    && !self.mods.contains(Modifiers::ALT)
                    && !c.is_control() =>
            {
                Some(c)
            }
            _ => None,
        }
    }
}

impl fmt::Display for Key {
    /// Human-readable form such as `Ctrl+Shift+Home`, `Ctrl+Space`, `Shift+Tab`, `F5`, `a`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mods.contains(Modifiers::CTRL) {
            f.write_str("Ctrl+")?;
        }
        if self.mods.contains(Modifiers::ALT) {
            f.write_str("Alt+")?;
        }
        if self.mods.contains(Modifiers::SHIFT) || self.code == KeyCode::BackTab {
            f.write_str("Shift+")?;
        }
        match self.code {
            KeyCode::Char(' ') => f.write_str("Space"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::Enter => f.write_str("Enter"),
            KeyCode::Tab | KeyCode::BackTab => f.write_str("Tab"),
            KeyCode::Backspace => f.write_str("Backspace"),
            KeyCode::Delete => f.write_str("Delete"),
            KeyCode::Insert => f.write_str("Insert"),
            KeyCode::Esc => f.write_str("Esc"),
            KeyCode::Left => f.write_str("Left"),
            KeyCode::Right => f.write_str("Right"),
            KeyCode::Up => f.write_str("Up"),
            KeyCode::Down => f.write_str("Down"),
            KeyCode::Home => f.write_str("Home"),
            KeyCode::End => f.write_str("End"),
            KeyCode::PageUp => f.write_str("PageUp"),
            KeyCode::PageDown => f.write_str("PageDown"),
            KeyCode::F(n) => write!(f, "F{n}"),
        }
    }
}

/// The canonical character for the three Ctrl+/ encodings (`0x1f`, Ctrl+7, Ctrl+_).
const COMMENT_CHAR: char = '/';

fn normalize_char(c: char, mods: Modifiers) -> Key {
    if !mods.contains(Modifiers::CTRL) {
        // Shift is already part of the character ('A', '!').
        return Key::new(KeyCode::Char(c), mods.without(Modifiers::SHIFT));
    }
    // Ctrl+/, Ctrl+7 and Ctrl+_ all arrive as 0x1f on a legacy terminal (reported by crossterm as
    // Ctrl+'7'); with the kitty protocol each has its own report. Ctrl+Shift+'-' is how Ctrl+_
    // is typed on a US keyboard.
    let is_underscore_chord = c == '-' && mods.contains(Modifiers::SHIFT);
    if matches!(c, '/' | '7' | '_') || is_underscore_chord {
        return Key::new(KeyCode::Char(COMMENT_CHAR), mods.without(Modifiers::SHIFT));
    }
    if c.is_alphabetic() {
        // Ctrl+Shift+letter stays distinguishable from Ctrl+letter, but the letter is always
        // lower case.
        let mut lower = c.to_lowercase();
        let letter = match (lower.next(), lower.next()) {
            (Some(l), None) => l,
            _ => c,
        };
        return Key::new(KeyCode::Char(letter), mods);
    }
    Key::new(KeyCode::Char(c), mods.without(Modifiers::SHIFT))
}

/// Normalizes a crossterm key event into a [`Key`], or `None` if Affe has no use for it (key
/// release, Alt+Home/End/PageUp/PageDown, Super/Hyper/Meta combinations, media and modifier-only
/// keys, …).
pub fn normalize_key(event: ct::KeyEvent) -> Option<Key> {
    if event.kind == ct::KeyEventKind::Release {
        return None;
    }
    if event
        .modifiers
        .intersects(ct::KeyModifiers::SUPER | ct::KeyModifiers::HYPER | ct::KeyModifiers::META)
    {
        return None;
    }
    let mods = Modifiers::from_crossterm(event.modifiers);
    let code = match event.code {
        ct::KeyCode::Char(c) => return Some(normalize_char(c, mods)),
        // NUL is Ctrl+Space; crossterm reports it as Char(' ') + CONTROL on unix, but `Null` is
        // what other platforms use.
        ct::KeyCode::Null => {
            return Some(Key::new(KeyCode::Char(' '), mods | Modifiers::CTRL));
        }
        ct::KeyCode::BackTab => {
            return Some(Key::new(KeyCode::BackTab, mods.without(Modifiers::SHIFT)));
        }
        ct::KeyCode::Tab if mods.contains(Modifiers::SHIFT) => {
            return Some(Key::new(KeyCode::BackTab, mods.without(Modifiers::SHIFT)));
        }
        ct::KeyCode::Tab => KeyCode::Tab,
        ct::KeyCode::Enter => KeyCode::Enter,
        ct::KeyCode::Backspace => KeyCode::Backspace,
        ct::KeyCode::Delete => KeyCode::Delete,
        ct::KeyCode::Insert => KeyCode::Insert,
        ct::KeyCode::Esc => KeyCode::Esc,
        ct::KeyCode::Left => KeyCode::Left,
        ct::KeyCode::Right => KeyCode::Right,
        ct::KeyCode::Up => KeyCode::Up,
        ct::KeyCode::Down => KeyCode::Down,
        ct::KeyCode::Home => KeyCode::Home,
        ct::KeyCode::End => KeyCode::End,
        ct::KeyCode::PageUp => KeyCode::PageUp,
        ct::KeyCode::PageDown => KeyCode::PageDown,
        ct::KeyCode::F(n @ 1..=24) => KeyCode::F(n),
        _ => return None,
    };
    // Affe ignores Alt combined with the navigation block (Alt+Home, Alt+End, ...).
    let navigation = matches!(
        code,
        KeyCode::Home | KeyCode::End | KeyCode::PageUp | KeyCode::PageDown
    );
    if navigation && mods.contains(Modifiers::ALT) {
        return None;
    }
    Some(Key::new(code, mods))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ct::{KeyEvent, KeyEventKind, KeyEventState, KeyModifiers as M};

    fn ev(code: ct::KeyCode, mods: M) -> KeyEvent {
        KeyEvent::new(code, mods)
    }

    fn norm(code: ct::KeyCode, mods: M) -> Option<Key> {
        normalize_key(ev(code, mods))
    }

    // The `KeyEvent` values used below are what crossterm 0.29's parser produces for the raw bytes
    // (`parse_event` is crate-private, so they are written out; the keylog pty smoke test feeds the
    // real bytes through the real parser).
    fn ctrl_comment_expected() -> Key {
        Key::ctrl(KeyCode::Char('/'))
    }

    #[test]
    fn ctrl_slash_has_three_encodings_and_one_canonical_key() {
        // 0x1f from a legacy terminal: crossterm reports Ctrl+'7'.
        assert_eq!(
            norm(ct::KeyCode::Char('7'), M::CONTROL),
            Some(ctrl_comment_expected())
        );
        // Kitty-protocol reports of Ctrl+/ and Ctrl+_.
        assert_eq!(
            norm(ct::KeyCode::Char('/'), M::CONTROL),
            Some(ctrl_comment_expected())
        );
        assert_eq!(
            norm(ct::KeyCode::Char('_'), M::CONTROL),
            Some(ctrl_comment_expected())
        );
        // Ctrl+_ typed as Ctrl+Shift+- (kitty reports the unshifted key with both modifiers).
        assert_eq!(
            norm(ct::KeyCode::Char('-'), M::CONTROL | M::SHIFT),
            Some(ctrl_comment_expected())
        );
        // Ctrl+- alone is something else.
        assert_eq!(
            norm(ct::KeyCode::Char('-'), M::CONTROL),
            Some(Key::ctrl(KeyCode::Char('-')))
        );
        // Plain '7', '/' and '_' are text.
        for c in ['7', '/', '_'] {
            assert_eq!(norm(ct::KeyCode::Char(c), M::NONE), Some(Key::char(c)));
        }
        // The other legacy control codes keep their own identity.
        assert_eq!(
            norm(ct::KeyCode::Char('4'), M::CONTROL),
            Some(Key::ctrl(KeyCode::Char('4')))
        );
    }

    #[test]
    fn ctrl_space_from_nul() {
        // crossterm 0.29 reports NUL as Char(' ') + CONTROL ...
        assert_eq!(
            norm(ct::KeyCode::Char(' '), M::CONTROL),
            Some(Key::ctrl(KeyCode::Char(' ')))
        );
        // ... and some platforms report KeyCode::Null.
        assert_eq!(
            norm(ct::KeyCode::Null, M::NONE),
            Some(Key::ctrl(KeyCode::Char(' ')))
        );
        // Plain and Shift+Space are the space character.
        assert_eq!(norm(ct::KeyCode::Char(' '), M::NONE), Some(Key::char(' ')));
        assert_eq!(norm(ct::KeyCode::Char(' '), M::SHIFT), Some(Key::char(' ')));
    }

    #[test]
    fn ctrl_letters_are_lower_case() {
        assert_eq!(
            norm(ct::KeyCode::Char('a'), M::CONTROL),
            Some(Key::ctrl(KeyCode::Char('a')))
        );
        assert_eq!(
            norm(ct::KeyCode::Char('Z'), M::CONTROL),
            Some(Key::ctrl(KeyCode::Char('z')))
        );
        // Ctrl+Shift+letter remains distinct from Ctrl+letter.
        assert_eq!(
            norm(ct::KeyCode::Char('c'), M::CONTROL | M::SHIFT),
            Some(Key::new(
                KeyCode::Char('c'),
                Modifiers::CTRL | Modifiers::SHIFT
            ))
        );
    }

    #[test]
    fn shift_is_folded_into_printable_characters() {
        assert_eq!(norm(ct::KeyCode::Char('A'), M::SHIFT), Some(Key::char('A')));
        assert_eq!(norm(ct::KeyCode::Char('!'), M::SHIFT), Some(Key::char('!')));
        assert_eq!(norm(ct::KeyCode::Char('ß'), M::NONE), Some(Key::char('ß')));
        assert_eq!(Key::char('A').text(), Some('A'));
        // Alt+x is not text.
        assert_eq!(
            norm(ct::KeyCode::Char('x'), M::ALT),
            Some(Key::alt(KeyCode::Char('x')))
        );
        assert_eq!(Key::alt(KeyCode::Char('x')).text(), None);
        assert_eq!(Key::ctrl(KeyCode::Char('a')).text(), None);
        assert_eq!(Key::plain(KeyCode::Enter).text(), None);
    }

    #[test]
    fn home_end_page_with_ctrl_and_shift() {
        for (code, expected) in [
            (ct::KeyCode::Home, KeyCode::Home),
            (ct::KeyCode::End, KeyCode::End),
            (ct::KeyCode::PageUp, KeyCode::PageUp),
            (ct::KeyCode::PageDown, KeyCode::PageDown),
        ] {
            assert_eq!(norm(code, M::NONE), Some(Key::plain(expected)));
            assert_eq!(norm(code, M::CONTROL), Some(Key::ctrl(expected)));
            assert_eq!(norm(code, M::SHIFT), Some(Key::shift(expected)));
            assert_eq!(norm(code, M::ALT), None, "Alt+{expected:?} must be ignored");
            assert_eq!(norm(code, M::ALT | M::CONTROL), None);
        }
    }

    #[test]
    fn shift_tab_is_back_tab_without_a_shift_modifier() {
        assert_eq!(
            norm(ct::KeyCode::BackTab, M::SHIFT),
            Some(Key::plain(KeyCode::BackTab))
        );
        assert_eq!(
            norm(ct::KeyCode::BackTab, M::NONE),
            Some(Key::plain(KeyCode::BackTab))
        );
        assert_eq!(
            norm(ct::KeyCode::Tab, M::SHIFT),
            Some(Key::plain(KeyCode::BackTab))
        );
        assert_eq!(
            norm(ct::KeyCode::Tab, M::NONE),
            Some(Key::plain(KeyCode::Tab))
        );
    }

    #[test]
    fn function_keys_f1_to_f12() {
        for n in 1..=12 {
            assert_eq!(
                norm(ct::KeyCode::F(n), M::NONE),
                Some(Key::plain(KeyCode::F(n)))
            );
        }
        assert_eq!(norm(ct::KeyCode::F(0), M::NONE), None);
        assert_eq!(norm(ct::KeyCode::F(25), M::NONE), None);
    }

    #[test]
    fn arrows_and_editing_keys_keep_modifiers() {
        assert_eq!(
            norm(ct::KeyCode::Left, M::SHIFT),
            Some(Key::shift(KeyCode::Left))
        );
        assert_eq!(
            norm(ct::KeyCode::Right, M::CONTROL),
            Some(Key::ctrl(KeyCode::Right))
        );
        assert_eq!(
            norm(ct::KeyCode::Up, M::CONTROL | M::SHIFT),
            Some(Key::new(KeyCode::Up, Modifiers::CTRL | Modifiers::SHIFT))
        );
        for (c, k) in [
            (ct::KeyCode::Esc, KeyCode::Esc),
            (ct::KeyCode::Enter, KeyCode::Enter),
            (ct::KeyCode::Backspace, KeyCode::Backspace),
            (ct::KeyCode::Delete, KeyCode::Delete),
            (ct::KeyCode::Insert, KeyCode::Insert),
        ] {
            assert_eq!(norm(c, M::NONE), Some(Key::plain(k)));
        }
    }

    #[test]
    fn release_and_unsupported_keys_are_dropped() {
        let release =
            KeyEvent::new_with_kind(ct::KeyCode::Char('a'), M::NONE, KeyEventKind::Release);
        assert_eq!(normalize_key(release), None);
        let repeat = KeyEvent::new_with_kind(ct::KeyCode::Char('a'), M::NONE, KeyEventKind::Repeat);
        assert_eq!(normalize_key(repeat), Some(Key::char('a')));
        assert_eq!(norm(ct::KeyCode::CapsLock, M::NONE), None);
        assert_eq!(norm(ct::KeyCode::Char('a'), M::SUPER), None);
        assert_eq!(norm(ct::KeyCode::Char('a'), M::META), None);
        // State flags (keypad, caps lock) do not matter.
        let with_state = KeyEvent::new_with_kind_and_state(
            ct::KeyCode::Char('1'),
            M::NONE,
            KeyEventKind::Press,
            KeyEventState::KEYPAD,
        );
        assert_eq!(normalize_key(with_state), Some(Key::char('1')));
    }

    #[test]
    fn display_names() {
        assert_eq!(Key::ctrl(KeyCode::Char('/')).to_string(), "Ctrl+/");
        assert_eq!(Key::ctrl(KeyCode::Char(' ')).to_string(), "Ctrl+Space");
        assert_eq!(Key::plain(KeyCode::BackTab).to_string(), "Shift+Tab");
        assert_eq!(
            Key::new(KeyCode::Home, Modifiers::CTRL | Modifiers::SHIFT).to_string(),
            "Ctrl+Shift+Home"
        );
        assert_eq!(Key::plain(KeyCode::F(5)).to_string(), "F5");
        assert_eq!(Key::char('x').to_string(), "x");
        assert_eq!(
            format!("{:?}", Modifiers::CTRL | Modifiers::SHIFT),
            "CTRL|SHIFT"
        );
        assert_eq!(format!("{:?}", Modifiers::NONE), "NONE");
    }
}
