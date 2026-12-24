//! [`Frame`]: a border with an optional title around one child.

use crate::buffer::{Buffer, Rect};
use crate::layout::{Axis, Dimension};
use crate::style::Style;
use crate::widget::{LayoutQuery, RenderCtx, Widget, WidgetId};

use super::{put, width_u16};

/// The box-drawing characters of the border (thin lines, as `prompt_toolkit.widgets.Border`).
pub(crate) const HORIZONTAL: &str = "─";
const VERTICAL: &str = "│";
const TOP_LEFT: &str = "┌";
const TOP_RIGHT: &str = "┐";
const BOTTOM_LEFT: &str = "└";
const BOTTOM_RIGHT: &str = "┘";

/// Draws a frame around `area`: the corners and edges in `border`, the title (if any, centred in
/// the top edge as `| Title |`) in `label`. Nothing inside the border is touched.
pub(crate) fn draw_border(buf: &mut Buffer, area: Rect, title: &str, border: Style, label: Style) {
    if area.width < 2 || area.height < 2 {
        return;
    }
    let inner = usize::from(area.width) - 2;
    let last_row = area.y + area.height - 1;
    let last_col = area.x + area.width - 1;

    // Top edge, with the title centred between two `|` separators.
    let title_block = if title.is_empty() {
        0
    } else {
        usize::from(width_u16(title)) + 4 // "| " + title + " |"
    };
    let (left, right) = if title_block == 0 {
        (inner, 0)
    } else {
        let spare = inner.saturating_sub(title_block);
        (spare / 2, spare - spare / 2)
    };
    put(buf, area, area.x, area.y, TOP_LEFT, border);
    let mut x = put(
        buf,
        area,
        area.x + 1,
        area.y,
        &HORIZONTAL.repeat(left),
        border,
    );
    if title_block > 0 {
        x = put(buf, area, x, area.y, "|", border);
        x = put(buf, area, x, area.y, &format!(" {title} "), label);
        x = put(buf, area, x, area.y, "|", border);
        put(buf, area, x, area.y, &HORIZONTAL.repeat(right), border);
    }
    put(buf, area, last_col, area.y, TOP_RIGHT, border);

    for y in area.y + 1..last_row {
        put(buf, area, area.x, y, VERTICAL, border);
        put(buf, area, last_col, y, VERTICAL, border);
    }
    put(buf, area, area.x, last_row, BOTTOM_LEFT, border);
    put(
        buf,
        area,
        area.x + 1,
        last_row,
        &HORIZONTAL.repeat(inner),
        border,
    );
    put(buf, area, last_col, last_row, BOTTOM_RIGHT, border);
}

/// A border (with an optional title) around one child; the child gets the area inside it.
///
/// Style classes: `frame` for the whole area, `frame.border` for the lines and `frame.label` for
/// the title. [`Frame::class`] adds a class that applies first to the frame *and to everything
/// inside it* (the find toolbar is a `Frame` of class `find-and-replace-toolbar`).
#[derive(Debug, Clone)]
pub struct Frame {
    child: [WidgetId; 1],
    title: String,
    class: Option<String>,
}

impl Frame {
    /// A frame around `child` without a title.
    pub fn new(child: WidgetId) -> Frame {
        Frame {
            child: [child],
            title: String::new(),
            class: None,
        }
    }

    /// Sets the title shown in the top edge.
    #[must_use]
    pub fn title(mut self, title: &str) -> Frame {
        self.title = title.to_owned();
        self
    }

    /// Sets an extra style class for the frame and its contents.
    #[must_use]
    pub fn class(mut self, class: &str) -> Frame {
        self.class = Some(class.to_owned());
        self
    }

    /// Changes the title.
    pub fn set_title(&mut self, title: &str) {
        self.title = title.to_owned();
    }

    /// The title.
    pub fn get_title(&self) -> &str {
        &self.title
    }

    /// The wrapped child.
    pub fn child(&self) -> WidgetId {
        self.child[0]
    }
}

impl<M> Widget<M> for Frame {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let extra = self
            .class
            .as_deref()
            .map_or(String::new(), |c| format!("class:{c} "));
        buf.fill(area, ctx.style(&format!("{extra}class:frame")));
        let border = ctx.style(&format!("{extra}class:frame class:frame.border"));
        let label = ctx.style(&format!("{extra}class:frame class:frame.label"));
        draw_border(buf, area, &self.title, border, label);
    }

    fn style_context(&self) -> Option<&str> {
        self.class.as_deref()
    }

    fn dimension(&self, axis: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
        let d = query.dimension(self.child[0], axis, cross.saturating_sub(2));
        Dimension::new(
            d.min.saturating_add(2),
            d.preferred.saturating_add(2),
            d.max.saturating_add(2),
            d.weight,
        )
    }

    fn children(&self) -> &[WidgetId] {
        &self.child
    }

    fn layout(&self, area: Rect, _query: &dyn LayoutQuery, out: &mut Vec<(WidgetId, Rect)>) {
        out.push((self.child[0], area.inset(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::Label;
    use crate::widgets::testutil::Harness;

    fn framed(w: u16, h: u16, title: &str) -> Harness<()> {
        let mut harness = Harness::<()>::new(w, h);
        let label = harness.ui.add(Label::new("inside"));
        let frame = harness.ui.add(Frame::new(label).title(title));
        harness.ui.set_root(frame);
        harness.draw();
        harness
    }

    #[test]
    fn frame_with_title_snapshot() {
        insta::assert_snapshot!(framed(20, 4, "Title").snapshot());
    }

    #[test]
    fn frame_without_title_snapshot() {
        insta::assert_snapshot!(framed(12, 3, "").snapshot());
    }

    #[test]
    fn title_is_centred_and_clipped() {
        assert_eq!(framed(21, 3, "Title").lines()[0], "┌─────| Title |─────┐");
        // Odd leftover: the extra cell goes to the right.
        assert_eq!(framed(20, 3, "Title").lines()[0], "┌────| Title |─────┐");
        // Too narrow for the title: clipped, never outside the frame.
        let h = framed(8, 3, "Long title");
        assert_eq!(h.lines()[0].chars().count(), 8);
        assert!(h.lines()[0].ends_with('┐'));
    }

    #[test]
    fn child_gets_the_inner_rect_and_size_includes_the_border() {
        let mut harness = Harness::<()>::new(20, 6);
        let label = harness.ui.add(Label::new("ab\ncd"));
        let frame = harness.ui.add(Frame::new(label));
        harness.ui.set_root(frame);
        harness.draw();
        assert_eq!(harness.ui.rect(label), Rect::new(1, 1, 18, 4));
    }

    #[test]
    fn tiny_areas_do_not_panic() {
        for (w, h) in [(0, 0), (1, 1), (2, 1), (1, 5), (2, 2), (3, 2)] {
            framed(w.max(1), h.max(1), "T");
        }
    }
}
