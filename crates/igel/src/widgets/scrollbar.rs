//! Scrollbar geometry and drawing, shared by [`ScrollView`](super::ScrollView) and
//! [`ListPopup`](super::ListPopup). It reproduces the patched `ScrollbarMargin` of the Python
//! editor.

use crate::buffer::{Buffer, Rect};
use crate::style::Style;

/// The rows `top..bottom` (relative to the top of the bar) covered by the scrollbar's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thumb {
    /// The first row of the button.
    pub top: u16,
    /// One past the last row of the button.
    pub bottom: u16,
}

impl Thumb {
    /// Whether `row` belongs to the button.
    pub const fn contains(self, row: u16) -> bool {
        self.top <= row && row < self.bottom
    }
}

/// The button of a scrollbar `height` rows tall for `content` lines of which `visible` are shown
/// starting at line `scroll`. `None` when there is nothing to show (no content or no room).
///
/// - the top is `height * scroll / content`, rounded down, and at most `height - 1`;
/// - the bottom is `height` when the last line is visible, else `height * (scroll + visible) /
///   content` rounded down;
/// - the bottom is then forced into `top + 1 ..= height`, so the button is at least one row high
///   and never leaves the bar, and, because both edges are rounded independently, it touches the
///   bottom exactly when the last line is visible.
///
/// ```
/// use igel::widgets::scrollbar::{Thumb, thumb};
/// // 100 lines, 10 visible in a bar of 10 rows, at the top: a one-row button.
/// assert_eq!(thumb(10, 100, 0, 10), Some(Thumb { top: 0, bottom: 1 }));
/// // Everything fits: the button fills the bar.
/// assert_eq!(thumb(10, 10, 0, 10), Some(Thumb { top: 0, bottom: 10 }));
/// ```
pub fn thumb(height: u16, content: usize, scroll: usize, visible: usize) -> Option<Thumb> {
    if height == 0 || content == 0 {
        return None;
    }
    let h = usize::from(height);
    let top = (h * scroll / content).min(h - 1);
    let bottom = if scroll + visible >= content {
        h
    } else {
        h * (scroll + visible) / content
    };
    let bottom = bottom.max(top + 1).min(h);
    Some(Thumb {
        top: top as u16,
        bottom: bottom as u16,
    })
}

/// A drag of a scrollbar's button with the mouse: what is fixed when the button is pressed.
///
/// A widget with a scrollbar starts a drag on a left-button press in the bar
/// ([`Drag::press`]), keeps it while the pointer is dragged (the `Ui` sends the drag and release
/// events to the pressed widget even when the pointer leaves it) and asks [`Drag::scroll`] for the
/// scroll position on every drag event and on the release.
///
/// - A press on the button holds it at the pressed row; a press on the track holds it at its
///   middle, so the button jumps under the pointer.
/// - The button follows the pointer: the scroll position is the first one whose button starts
///   where the pointer put it (or, when there are fewer lines than rows and the button moves in
///   steps, the one whose button starts closest to it), so dragging back and forth is stable, and
///   grabbing the button without moving it does not scroll. Above the bar the view is at the top;
///   with the button at the bottom of the bar it is at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drag {
    /// The row of the button held by the pointer, counted from the button's top.
    pub grab: u16,
    /// The height of the button at the press (kept for the whole drag so it does not wobble).
    pub height: u16,
}

impl Drag {
    /// Starts a drag with a press at `row` of the bar (counted from its top) whose button is
    /// `thumb`.
    pub fn press(thumb: Thumb, row: u16) -> Drag {
        let height = thumb.bottom - thumb.top;
        let grab = if thumb.contains(row) {
            row - thumb.top
        } else {
            height / 2
        };
        Drag { grab, height }
    }

    /// The scroll position for the pointer at `row` of the bar (counted from its top; negative or
    /// past the bar when the pointer left it), for a bar `bar_height` rows tall that shows
    /// `visible` of `content` lines and is now scrolled to `scroll`; at most `max_scroll`. Uses the
    /// geometry of [`thumb`].
    pub fn scroll(
        self,
        row: i32,
        bar_height: u16,
        content: usize,
        visible: usize,
        scroll: usize,
        max_scroll: usize,
    ) -> usize {
        let top = row - i32::from(self.grab);
        if top < 0 || bar_height == 0 || content == 0 {
            return 0;
        }
        let top = top as usize;
        let h = usize::from(bar_height);
        if thumb(bar_height, content, scroll, visible).is_some_and(|t| usize::from(t.top) == top) {
            return scroll; // the button stays where it is
        }
        if top == 0 {
            return 0;
        }
        if top + usize::from(self.height) >= h {
            return max_scroll;
        }
        // The button moves in steps of several rows when there are fewer lines than rows: take the
        // position whose button starts closest to `top`. `first` is the first position whose
        // button starts at `top` or below (`h * scroll / content >= top`), `first - 1` the last one
        // above it; a tie goes to `first`.
        let first = (top * content).div_ceil(h).min(max_scroll);
        if first == 0 {
            return 0;
        }
        let top_at = |s| thumb(bar_height, content, s, visible).map_or(0, |t| usize::from(t.top));
        if top.abs_diff(top_at(first - 1)) < top.abs_diff(top_at(first)) {
            first - 1
        } else {
            first
        }
    }
}

/// Draws a one-column scrollbar in `column` (a rectangle one cell wide) with the given styles.
pub fn draw(
    buf: &mut Buffer,
    column: Rect,
    thumb: Option<Thumb>,
    background: Style,
    button: Style,
) {
    let Some(thumb) = thumb else { return };
    for row in 0..column.height {
        let style = if thumb.contains(row) {
            button
        } else {
            background
        };
        buf.fill(Rect::new(column.x, column.y + row, 1, 1), style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn empty_content_or_height_has_no_thumb() {
        assert_eq!(thumb(10, 0, 0, 0), None);
        assert_eq!(thumb(0, 10, 0, 5), None);
    }

    #[test]
    fn full_content_fills_the_window() {
        assert_eq!(thumb(8, 5, 0, 5), Some(Thumb { top: 0, bottom: 8 }));
        assert_eq!(thumb(8, 8, 0, 8), Some(Thumb { top: 0, bottom: 8 }));
    }

    #[test]
    fn last_line_visible_touches_the_bottom() {
        // 25 lines, 10 visible: the maximum scroll is 15.
        let t = thumb(10, 25, 15, 10).unwrap();
        assert_eq!(t.bottom, 10);
        assert!(t.top < 10);
    }

    #[test]
    fn thumb_is_clamped_to_one_row_and_inside_the_bar() {
        // A huge document in a short bar: still one row, and never past the bar.
        assert_eq!(thumb(4, 100_000, 0, 3), Some(Thumb { top: 0, bottom: 1 }));
        let t = thumb(4, 100_000, 99_990, 3).unwrap();
        assert_eq!(t, Thumb { top: 3, bottom: 4 });
        // Scrolled beyond the end (stale scroll value): clamped, not a panic.
        assert_eq!(thumb(4, 10, 50, 3), Some(Thumb { top: 3, bottom: 4 }));
    }

    /// Dragging to any row and releasing there leaves the button as close to the pointer as the
    /// scroll positions allow (or at an end of the bar), and the scroll position stays in range.
    /// An exhaustive sweep of small bars, plus a few long documents.
    #[test]
    fn a_dragged_button_follows_the_pointer() {
        let mut contents: Vec<usize> = (1..=40).collect();
        contents.extend([97, 1000, 2999]);
        for h in 2u16..=32 {
            for &content in &contents {
                let mut visibles = vec![1, 2, usize::from(h) / 2, usize::from(h)];
                visibles.dedup();
                for visible in visibles {
                    let max = content.saturating_sub(visible);
                    // The top of the button at every scroll position (non-decreasing).
                    let tops: Vec<i32> = (0..=max)
                        .map(|s| i32::from(thumb(h, content, s, visible).unwrap().top))
                        .collect();
                    for start in [0, max / 2, max] {
                        let t = thumb(h, content, start, visible).unwrap();
                        for press in 0..h {
                            let drag = Drag::press(t, press);
                            for to in -2..i32::from(h) + 3 {
                                let scroll = drag.scroll(to, h, content, visible, start, max);
                                let case = (h, content, visible, start, press, to);
                                assert!(scroll <= max, "{case:?}");
                                let moved = tops[scroll];
                                let wanted = to - i32::from(drag.grab);
                                if wanted <= 0 {
                                    assert_eq!(moved, 0, "{case:?}");
                                } else if wanted + i32::from(drag.height) < i32::from(h) {
                                    let i = tops.partition_point(|&top| top < wanted);
                                    let nearest = [i.saturating_sub(1), i.min(max)]
                                        .map(|s| tops[s].abs_diff(wanted))
                                        .into_iter()
                                        .min()
                                        .unwrap();
                                    assert_eq!(moved.abs_diff(wanted), nearest, "{case:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_button_moving_in_steps_snaps_to_the_nearest_position() {
        // 6 lines, 1 visible, in a bar of 30 rows: the button is 5 rows high and every line moves
        // it by 5 rows. Held at its top row and dragged down:
        let t = thumb(30, 6, 0, 1).unwrap();
        assert_eq!(t, Thumb { top: 0, bottom: 5 });
        let drag = Drag::press(t, 0);
        // 1 or 2 rows: closer to row 0 than to row 5, the view stays at the top.
        assert_eq!(drag.scroll(1, 30, 6, 1, 0, 5), 0);
        assert_eq!(drag.scroll(2, 30, 6, 1, 0, 5), 0);
        // 3 rows: closer to row 5, one line down.
        assert_eq!(drag.scroll(3, 30, 6, 1, 0, 5), 1);
        assert_eq!(drag.scroll(8, 30, 6, 1, 0, 5), 2);
    }

    #[test]
    fn grabbing_the_button_without_moving_it_keeps_the_scroll() {
        // 100 lines, 10 visible, scrolled to 5: the button is row 0 (`10 * 5 / 100 = 0`).
        let t = thumb(10, 100, 5, 10).unwrap();
        assert_eq!(t, Thumb { top: 0, bottom: 1 });
        let drag = Drag::press(t, 0);
        assert_eq!(drag.scroll(0, 10, 100, 10, 5, 90), 5);
        // Moved one row down: the first position whose button starts at row 1.
        assert_eq!(drag.scroll(1, 10, 100, 10, 5, 90), 10);
        // Above the bar: the top; below it: the end.
        assert_eq!(drag.scroll(-3, 10, 100, 10, 50, 90), 0);
        assert_eq!(drag.scroll(30, 10, 100, 10, 5, 90), 90);
    }

    #[test]
    fn a_press_on_the_track_holds_the_button_at_its_middle() {
        let t = Thumb { top: 0, bottom: 4 };
        assert_eq!(Drag::press(t, 2), Drag { grab: 2, height: 4 });
        assert_eq!(Drag::press(t, 7), Drag { grab: 2, height: 4 });
    }

    proptest! {
        #[test]
        fn thumb_always_fits(h in 1u16..80, content in 1usize..5000, scroll in 0usize..6000, visible in 0usize..100) {
            let t = thumb(h, content, scroll, visible).unwrap();
            prop_assert!(t.top < t.bottom);
            prop_assert!(t.bottom <= h);
            if scroll + visible >= content {
                prop_assert_eq!(t.bottom, h);
            }
        }
    }
}
