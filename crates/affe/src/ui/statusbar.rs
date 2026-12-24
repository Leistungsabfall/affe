//! The top and bottom status bars (`149165e:src/toolbars/top.py` and `149165e:src/toolbars/bottom.py`).
//!
//! [`StatusBar`] is a one-row widget showing left- and right-aligned styled fragments on the
//! `statusbar` background. The text of each bar is produced by plain functions
//! ([`top_fragments`], [`bottom_right_text`]) so it can be tested without a terminal; the
//! application feeds the results into the widgets before each frame.

use igel::style::Style;
use igel::text::{grapheme_cells, str_width};
use igel::{Buffer, Rect, RenderCtx, Widget};

/// The status emoji, one picked at random at startup (Requirement 15.6).
pub const EMOJIS: [&str; 8] = ["🐵", "🙈", "🙉", "🙊", "🐒", "🦍", "🦧", "🍌"];

/// The fixed left text of the bottom bar.
pub const BOTTOM_LEFT_TEXT: &str = " Esc = Exit | F7 = Menu | F12 = Readme";

const BAR: &str = "class:statusbar";
const READ_ONLY: &str = "class:statusbar class:read-only-indicator";
const GIT_BRANCH: &str = "class:statusbar class:git-branch";
const GIT_DIRTY: &str = "class:statusbar class:git-modified-indicator";

/// The git part of the top bar: the branch, and whether the file is dirty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitStatus<'a> {
    /// The branch name (`detached*` for a detached HEAD).
    pub branch: &'a str,
    /// Whether `git status` lists the file: a `*` follows the branch.
    pub dirty: bool,
}

/// A piece of status text with the style string it is drawn in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fragment {
    /// The text.
    pub text: String,
    /// A style string resolved against the stylesheet (`class:statusbar`, …).
    pub style: &'static str,
}

impl Fragment {
    fn new(text: impl Into<String>, style: &'static str) -> Fragment {
        Fragment {
            text: text.into(),
            style,
        }
    }
}

/// The content of the top bar: ` <path>`, `*` if the text is unsaved, ` ` and a bold
/// `[READ-ONLY]` if the file is read-only, and, inside a git repository, ` ` and `(<branch>)` in
/// the `git-branch` colour with a `*` in the `git-modified-indicator` colour if the file is dirty.
pub fn top_fragments(
    path: &str,
    unsaved: bool,
    read_only: bool,
    git: Option<GitStatus<'_>>,
) -> Vec<Fragment> {
    let mut out = vec![Fragment::new(" ", BAR), Fragment::new(path, BAR)];
    if unsaved {
        out.push(Fragment::new("*", BAR));
    }
    if read_only {
        out.push(Fragment::new(" ", BAR));
        out.push(Fragment::new("[READ-ONLY]", READ_ONLY));
    }
    if let Some(git) = git {
        out.push(Fragment::new(" ", BAR));
        out.push(Fragment::new(format!("({})", git.branch), GIT_BRANCH));
        if git.dirty {
            out.push(Fragment::new("*", GIT_DIRTY));
        }
    }
    out
}

/// The right part of the bottom bar: `{info} {row:>5}:{col:<3} {emoji} ` with 1-based `row` and
/// `col` (`'{} {}:{} {} '.format(...)` with `rjust(5)` and `ljust(3)` in Python). `info` is the
/// selection info (see [`selection_info`]) or, while the find toolbar is shown, the search info
/// (see [`crate::find::FindIndex::info`]).
pub fn bottom_right_text(info: &str, row: usize, col: usize, emoji: &str) -> String {
    format!("{info} {row:>5}:{col:<3} {emoji} ")
}

/// The selection info of the bottom bar: `(selected chars: {chars}, lines: {lines})`.
pub fn selection_info(chars: usize, lines: usize) -> String {
    format!("(selected chars: {chars}, lines: {lines})")
}

/// The bottom bar content for the given selection info (empty for none) and cursor position.
pub fn bottom_fragments(
    info: &str,
    row: usize,
    col: usize,
    emoji: &str,
) -> (Vec<Fragment>, Vec<Fragment>) {
    (
        vec![Fragment::new(BOTTOM_LEFT_TEXT, BAR)],
        vec![Fragment::new(bottom_right_text(info, row, col, emoji), BAR)],
    )
}

/// A one-row bar with left- and right-aligned fragments.
///
/// Where the two sides do not both fit, the right side (the cursor position) is kept whole and the
/// left side is cut (Python splits the row in two equal halves and cuts each).
#[derive(Debug, Default)]
pub struct StatusBar {
    left: Vec<Fragment>,
    right: Vec<Fragment>,
}

impl StatusBar {
    /// An empty bar.
    pub fn new() -> StatusBar {
        StatusBar::default()
    }

    /// Replaces the content.
    pub fn set(&mut self, left: Vec<Fragment>, right: Vec<Fragment>) {
        self.left = left;
        self.right = right;
    }

    /// The left text, fragments concatenated.
    #[cfg(test)]
    pub fn left_text(&self) -> String {
        self.left.iter().map(|f| f.text.as_str()).collect()
    }

    /// The right text, fragments concatenated.
    #[cfg(test)]
    pub fn right_text(&self) -> String {
        self.right.iter().map(|f| f.text.as_str()).collect()
    }
}

/// The longest prefix of `text` that fits in `width` cells (a wide grapheme is not split).
fn fit(text: &str, width: usize) -> &str {
    let mut used = 0;
    let mut end = 0;
    for g in grapheme_cells(text) {
        if used + g.width > width {
            break;
        }
        used += g.width;
        end += g.text.len();
    }
    &text[..end]
}

/// Draws `fragments` from column `x` for at most `room` cells.
fn draw(
    buf: &mut Buffer,
    ctx: &RenderCtx<'_>,
    fragments: &[Fragment],
    x: u16,
    y: u16,
    room: usize,
) {
    let mut x = x;
    let mut room = room;
    for fragment in fragments {
        let text = fit(&fragment.text, room);
        let style: Style = ctx.style(fragment.style);
        buf.set_string(x, y, text, style);
        let w = str_width(text);
        x += w as u16;
        room -= w;
    }
}

impl<M> Widget<M> for StatusBar {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        if area.is_empty() {
            return;
        }
        buf.fill(area, ctx.style(BAR));
        let width = usize::from(area.width);
        let right_width: usize = self.right.iter().map(|f| str_width(&f.text)).sum();
        let right_width = right_width.min(width);
        draw(
            buf,
            ctx,
            &self.right,
            area.x + (width - right_width) as u16,
            area.y,
            right_width,
        );
        draw(buf, ctx, &self.left, area.x, area.y, width - right_width);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_bar_text() {
        let text = |f: Vec<Fragment>| f.iter().map(|f| f.text.clone()).collect::<String>();
        assert_eq!(
            text(top_fragments("notes.txt", false, false, None)),
            " notes.txt"
        );
        assert_eq!(
            text(top_fragments("notes.txt", true, false, None)),
            " notes.txt*"
        );
        assert_eq!(
            text(top_fragments("a/b.txt", false, true, None)),
            " a/b.txt [READ-ONLY]"
        );
        // `*` comes before the read-only marker.
        assert_eq!(
            text(top_fragments("x", true, true, None)),
            " x* [READ-ONLY]"
        );
    }

    #[test]
    fn top_bar_shows_the_branch_and_the_dirty_marker_in_a_repository() {
        let text = |f: &[Fragment]| f.iter().map(|f| f.text.clone()).collect::<String>();
        let git = |branch, dirty| Some(GitStatus { branch, dirty });
        let clean = top_fragments("a.txt", false, false, git("main", false));
        assert_eq!(text(&clean), " a.txt (main)");
        let dirty = top_fragments("a.txt", true, true, git("detached*", true));
        assert_eq!(text(&dirty), " a.txt* [READ-ONLY] (detached*)*");
        // Styles: the branch in the git-branch colour, the star in the indicator's.
        let branch = &dirty[dirty.len() - 2];
        assert_eq!(branch.text, "(detached*)");
        assert_eq!(branch.style, "class:statusbar class:git-branch");
        let star = dirty.last().unwrap();
        assert_eq!(star.style, "class:statusbar class:git-modified-indicator");
        // The separating space is in the plain bar style.
        assert_eq!(dirty[dirty.len() - 3].style, "class:statusbar");
    }

    #[test]
    fn read_only_marker_is_bold_only_on_the_marker() {
        let f = top_fragments("x", false, true, None);
        assert_eq!(f.last().unwrap().text, "[READ-ONLY]");
        assert!(f.last().unwrap().style.contains("read-only-indicator"));
        assert!(!f[0].style.contains("read-only-indicator"));
    }

    #[test]
    fn bottom_right_text_matches_the_python_format() {
        assert_eq!(bottom_right_text("", 1, 1, "🐵"), "     1:1   🐵 ");
        assert_eq!(bottom_right_text("", 12345, 100, "🍌"), " 12345:100 🍌 ");
        assert_eq!(
            bottom_right_text("", 123456, 1000, "🙈"),
            " 123456:1000 🙈 "
        );
        assert_eq!(
            bottom_right_text("(selected chars: 3, lines: 1)", 2, 5, "🦍"),
            "(selected chars: 3, lines: 1)     2:5   🦍 "
        );
    }

    #[test]
    fn selection_info_text() {
        assert_eq!(selection_info(5, 1), "(selected chars: 5, lines: 1)");
        let (_, right) = bottom_fragments(&selection_info(12, 3), 4, 2, "🐵");
        assert_eq!(
            right[0].text,
            "(selected chars: 12, lines: 3)     4:2   🐵 "
        );
    }

    #[test]
    fn all_emojis_are_the_documented_ones() {
        assert_eq!(EMOJIS.concat(), "🐵🙈🙉🙊🐒🦍🦧🍌");
    }
}
