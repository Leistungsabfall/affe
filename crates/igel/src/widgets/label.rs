//! [`Label`]: static or mutable multi-line text.

use crate::buffer::{Buffer, Rect};
use crate::layout::{Axis, Dimension};
use crate::text::str_width;
use crate::widget::{LayoutQuery, RenderCtx, Widget};

use super::{put, to_u16};

/// Multi-line text. Its width is that of the longest line and its height the number of lines.
///
/// Style class: `label` (or the one set with [`Label::class`]). The text can be changed at any
/// time with [`Label::set_text`], for instance through [`Ui::get_mut`](crate::Ui::get_mut).
#[derive(Debug, Clone)]
pub struct Label {
    lines: Vec<String>,
    class: String,
}

impl Label {
    /// A label showing `text`; `\n` starts a new line.
    pub fn new(text: &str) -> Label {
        let mut label = Label {
            lines: Vec::new(),
            class: "label".to_owned(),
        };
        label.set_text(text);
        label
    }

    /// Replaces the text.
    pub fn set_text(&mut self, text: &str) {
        self.lines = text
            .replace("\r\n", "\n")
            .split('\n')
            .map(str::to_owned)
            .collect();
    }

    /// The text, lines joined with `\n`.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Sets the style class (default `label`).
    #[must_use]
    pub fn class(mut self, class: &str) -> Label {
        self.class = class.to_owned();
        self
    }

    /// The width of the longest line, in cells.
    pub fn text_width(&self) -> u16 {
        to_u16(self.lines.iter().map(|l| str_width(l)).max().unwrap_or(0))
    }
}

impl<M> Widget<M> for Label {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style(&format!("class:{}", self.class));
        buf.fill(area, style);
        for (row, line) in self.lines.iter().enumerate() {
            let y = u32::from(area.y) + row as u32;
            if y >= area.bottom() {
                break;
            }
            put(buf, area, area.x, y as u16, line, style);
        }
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => Dimension::fixed(self.text_width()),
            Axis::Vertical => Dimension::fixed(to_u16(self.lines.len())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testutil::Harness;

    #[test]
    fn multi_line_label_snapshot() {
        let mut h = Harness::<()>::new(14, 4);
        let id = h.ui.add(Label::new("Hello\nwörld 世界"));
        h.ui.set_root(id);
        h.draw();
        insta::assert_snapshot!(h.snapshot());
    }

    #[test]
    fn size_is_longest_line_by_line_count_and_text_is_mutable() {
        let mut label = Label::new("ab\nabcd 世\n");
        assert_eq!(label.text_width(), 7);
        let q = crate::widgets::testutil::NoQuery;
        let w = Widget::<()>::dimension(&label, Axis::Horizontal, 0, &q);
        let hgt = Widget::<()>::dimension(&label, Axis::Vertical, 0, &q);
        assert_eq!((w.preferred, hgt.preferred), (7, 3));
        label.set_text("x");
        assert_eq!((label.text(), label.text_width()), ("x".to_owned(), 1));
    }

    #[test]
    fn text_is_clipped_to_the_area() {
        let mut h = Harness::<()>::new(4, 2);
        let id = h.ui.add(Label::new("abcdefgh\nij"));
        h.ui.set_root(id);
        h.draw();
        assert_eq!(h.lines(), ["abcd", "ij"]);
    }
}
