//! [`ListPopup`]: the cursor-anchored completion list.

use crate::buffer::{Buffer, Rect};
use crate::layout::{Axis, Dimension};
use crate::mouse::{MouseButton, MouseKind, WheelDirection};
use crate::text::str_width;
use crate::widget::{EventCtx, EventResult, InputEvent, LayoutQuery, RenderCtx, Widget};

use super::{put, scrollbar, to_u16};

/// The most rows a [`ListPopup`] asks for (`CompletionsMenu(max_height=16)`).
pub const LIST_POPUP_MAX_HEIGHT: u16 = 16;

/// The least width of the items column, padding included (`CompletionsMenuControl.MIN_WIDTH`).
pub const LIST_POPUP_MIN_WIDTH: usize = 7;

/// How many rows around the selected item are kept visible while scrolling
/// (`CompletionsMenu(scroll_offset=1)`).
pub const LIST_POPUP_SCROLL_OFFSET: usize = 1;

type OnPick<M> = Box<dyn Fn(usize) -> M>;

/// A list of choices in a small box, meant to float next to the text cursor.
///
/// # Using it
///
/// Open it as a non-modal float anchored at the cursor and let it keep the keyboard focus where it
/// is:
///
/// ```ignore
/// let popup = ui.add(ListPopup::<Msg>::new(items));
/// ui.open_float(popup, FloatOptions::popup(Placement::Cursor));
/// ```
///
/// The popup never takes the focus ([`Widget::is_focusable`] is false) and ignores every key: the
/// application decides which keys drive it (the editor's completion keys), reads them in its
/// handler or global fallback and calls [`ListPopup::select_next`] / [`select_prev`](ListPopup::select_prev)
/// through [`Ui::get_mut`](crate::Ui::get_mut); [`ListPopup::selected`] says what to insert.
///
/// # Selection
///
/// Nothing is selected at first (`selected() == None`, as in prompt_toolkit: the text typed so
/// far is the "current" candidate). `select_next` goes `None → 0 → 1 → … → last → None`,
/// `select_prev` goes the other way round, so cycling returns to "nothing selected".
///
/// # Size and scrolling
///
/// The popup is as wide as its longest item plus one cell of padding on each side, at least
/// [`LIST_POPUP_MIN_WIDTH`] cells, plus a scrollbar column on the right that is always there (its
/// button fills it when every item is visible, as in prompt_toolkit), and at most
/// [`LIST_POPUP_MAX_HEIGHT`] rows high; the `Ui` shortens it further when the screen is small. When
/// the selection moves, the view scrolls just enough to keep [`LIST_POPUP_SCROLL_OFFSET`] rows
/// between the selected item and the edge of the box (except at the ends of the list). Clicking an
/// item selects it and, on release, emits the message of [`ListPopup::on_pick`]. The mouse wheel
/// scrolls the view without changing the selection, and so does dragging the scrollbar (see
/// [`scrollbar::Drag`]; a press on the scrollbar never selects or picks an item).
///
/// # Style classes
///
/// `completion-menu` (background), `completion-menu.completion` (an item),
/// `completion-menu.completion.current` (the selected item), `scrollbar.background`,
/// `scrollbar.button`.
pub struct ListPopup<M = ()> {
    items: Vec<String>,
    /// The display width of the widest item, kept up to date by [`ListPopup::new`] and
    /// [`ListPopup::set_items`] so that laying out a popup with tens of thousands of items does
    /// not measure them all on every frame.
    widest: usize,
    selected: Option<usize>,
    /// The first visible item.
    top: usize,
    /// The rows available in the last render.
    viewport: u16,
    on_pick: Option<OnPick<M>>,
    /// A drag of the scrollbar in progress.
    drag: Option<scrollbar::Drag>,
}

/// The display width of the widest of `items`.
fn widest(items: &[String]) -> usize {
    items.iter().map(|i| str_width(i)).max().unwrap_or(0)
}

impl<M> ListPopup<M> {
    /// A popup listing `items`, nothing selected.
    pub fn new(items: Vec<String>) -> ListPopup<M> {
        ListPopup {
            widest: widest(&items),
            items,
            selected: None,
            top: 0,
            viewport: 0,
            on_pick: None,
            drag: None,
        }
    }

    /// Sets the function producing the message emitted when an item is clicked (the argument is
    /// the item's index).
    #[must_use]
    pub fn on_pick(mut self, f: impl Fn(usize) -> M + 'static) -> ListPopup<M> {
        self.on_pick = Some(Box::new(f));
        self
    }

    /// Replaces the items; the selection and the scroll are reset.
    pub fn set_items(&mut self, items: Vec<String>) {
        self.widest = widest(&items);
        self.items = items;
        self.selected = None;
        self.top = 0;
    }

    /// The items.
    pub fn items(&self) -> &[String] {
        &self.items
    }

    /// The number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The index of the selected item.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The selected item's text.
    pub fn selected_item(&self) -> Option<&str> {
        self.selected
            .and_then(|i| self.items.get(i))
            .map(String::as_str)
    }

    /// The first visible item (the scroll position).
    pub fn top(&self) -> usize {
        self.top
    }

    /// Selects item `index` (or nothing) and scrolls it into view. Out-of-range indexes select
    /// nothing.
    pub fn select(&mut self, index: Option<usize>) {
        self.selected = index.filter(|&i| i < self.items.len());
        self.reveal();
    }

    /// Selects the next item: `None → 0 → … → last → None`.
    pub fn select_next(&mut self) {
        let next = match self.selected {
            _ if self.items.is_empty() => None,
            None => Some(0),
            Some(i) if i + 1 < self.items.len() => Some(i + 1),
            Some(_) => None,
        };
        self.select(next);
    }

    /// Selects the previous item: `None → last → … → 0 → None`.
    pub fn select_prev(&mut self) {
        let prev = match self.selected {
            _ if self.items.is_empty() => None,
            None => Some(self.items.len() - 1),
            Some(0) => None,
            Some(i) => Some(i - 1),
        };
        self.select(prev);
    }

    /// The rows the popup is shown with: what the last render had, or what it will ask for.
    fn rows(&self) -> usize {
        if self.viewport > 0 {
            usize::from(self.viewport)
        } else {
            self.items.len().min(usize::from(LIST_POPUP_MAX_HEIGHT))
        }
    }

    /// Scrolls for the scrollbar drag `drag` with the pointer at screen row `y` of a popup in `area`
    /// (the selection does not change).
    fn drag_to(&mut self, drag: scrollbar::Drag, y: u16, area: Rect) {
        let rows = usize::from(area.height);
        self.top = drag.scroll(
            i32::from(y) - i32::from(area.y),
            area.height,
            self.items.len(),
            rows,
            self.top,
            self.items.len().saturating_sub(rows),
        );
    }

    /// Scrolls so that the selected item is at least [`LIST_POPUP_SCROLL_OFFSET`] rows from the
    /// edges of the box, unless that edge is the start or end of the list.
    fn reveal(&mut self) {
        let rows = self.rows();
        let len = self.items.len();
        let Some(sel) = self.selected else {
            self.top = self.top.min(len.saturating_sub(rows));
            return;
        };
        if rows == 0 {
            return;
        }
        // The offset cannot exceed what fits above and below the item in the box.
        let offset = LIST_POPUP_SCROLL_OFFSET.min((rows - 1) / 2);
        if sel < self.top + offset {
            self.top = sel.saturating_sub(offset);
        }
        if sel + offset >= self.top + rows {
            self.top = sel + offset + 1 - rows;
        }
        self.top = self.top.min(len.saturating_sub(rows));
    }
}

impl<M: 'static> Widget<M> for ListPopup<M> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        buf.fill(area, ctx.style("class:completion-menu"));
        if area.is_empty() {
            return;
        }
        // The selection is brought into view when it changes (or when the room for the box does),
        // not on every frame, so that the wheel can scroll it out of sight.
        if self.viewport != area.height {
            self.viewport = area.height;
            self.reveal();
        }
        self.top = self
            .top
            .min(self.items.len().saturating_sub(usize::from(area.height)));
        let rows = usize::from(area.height);
        let bar = area.width > 1;
        let text_width = area.width - u16::from(bar);
        let item = ctx.style("class:completion-menu class:completion-menu.completion");
        let current = ctx.style("class:completion-menu class:completion-menu.completion.current");
        let text_area = Rect::new(area.x, area.y, text_width, area.height);
        for (row, (i, text)) in self
            .items
            .iter()
            .enumerate()
            .skip(self.top)
            .take(rows)
            .enumerate()
        {
            let style = if self.selected == Some(i) {
                current
            } else {
                item
            };
            let y = area.y + row as u16;
            buf.fill(Rect::new(area.x, y, text_width, 1), style);
            put(buf, text_area, area.x + 1, y, text, style);
        }
        if bar {
            let thumb = scrollbar::thumb(area.height, self.items.len(), self.top, rows);
            scrollbar::draw(
                buf,
                Rect::new(area.x + area.width - 1, area.y, 1, area.height),
                thumb,
                ctx.style("class:scrollbar.background"),
                ctx.style("class:scrollbar.button"),
            );
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let InputEvent::Mouse(m) = event else {
            return EventResult::Ignored;
        };
        let area = ctx.area();
        let row = usize::from(m.y.saturating_sub(area.y));
        let index = self.top + row;
        let rows = usize::from(area.height);
        let on_bar = area.width > 1 && m.x == area.x + area.width - 1 && area.contains(m.x, m.y);
        match m.kind {
            // The scrollbar: a press grabs the button, drag and release move it (no pick).
            MouseKind::Down(MouseButton::Left) if on_bar => {
                let Some(thumb) = scrollbar::thumb(area.height, self.items.len(), self.top, rows)
                else {
                    return EventResult::Ignored;
                };
                let drag = scrollbar::Drag::press(thumb, m.y - area.y);
                self.drag = Some(drag);
                self.drag_to(drag, m.y, area);
            }
            MouseKind::Drag(MouseButton::Left) if self.drag.is_some() => {
                if let Some(drag) = self.drag {
                    self.drag_to(drag, m.y, area);
                }
            }
            MouseKind::Up(MouseButton::Left) if self.drag.is_some() => {
                if let Some(drag) = self.drag.take() {
                    self.drag_to(drag, m.y, area);
                }
            }
            MouseKind::Down(MouseButton::Left) => {
                if index < self.items.len() {
                    self.select(Some(index));
                }
            }
            MouseKind::Up(MouseButton::Left) => {
                if area.contains(m.x, m.y)
                    && index < self.items.len()
                    && self.selected == Some(index)
                    && let Some(f) = &self.on_pick
                {
                    ctx.emit(f(index));
                }
            }
            MouseKind::Wheel { direction, count } => {
                let rows = self.rows();
                let max = self.items.len().saturating_sub(rows);
                let step = count as usize;
                self.top = match direction {
                    WheelDirection::Up => self.top.saturating_sub(step),
                    WheelDirection::Down => (self.top + step).min(max),
                };
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => {
                Dimension::fixed(to_u16((self.widest + 2).max(LIST_POPUP_MIN_WIDTH) + 1))
            }
            Axis::Vertical => Dimension::fixed(to_u16(self.items.len()).min(LIST_POPUP_MAX_HEIGHT)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::{Key, KeyCode};
    use crate::style::Color;
    use crate::widget::{FloatOptions, HSplit, Placement, WidgetId};
    use crate::widgets::testutil::Harness;
    use crate::widgets::{Checkbox, Label};

    fn words(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("word{i:02}")).collect()
    }

    /// A base layer (focusable checkbox on top of a label) with the popup open at (4, 2).
    fn open(w: u16, h: u16, items: Vec<String>) -> (Harness<String>, WidgetId, WidgetId) {
        let mut harness = Harness::new(w, h);
        let check = harness
            .ui
            .add(Checkbox::new("c").on_toggle(|on| format!("toggled={on}")));
        let text = harness.ui.add(Label::new(&"x".repeat(usize::from(w))));
        let root = harness.ui.add(
            HSplit::new()
                .child(check, Dimension::fixed(1))
                .child(text, Dimension::fill()),
        );
        harness.ui.set_root(root);
        let popup = harness
            .ui
            .add(ListPopup::<String>::new(items).on_pick(|i| format!("picked {i}")));
        harness.ui.open_float(
            popup,
            FloatOptions::popup(Placement::Anchored { x: 4, y: 2 }),
        );
        harness.draw();
        (harness, popup, check)
    }

    fn popup(h: &mut Harness<String>, id: WidgetId) -> &mut ListPopup<String> {
        h.ui.get_mut::<ListPopup<String>>(id).unwrap()
    }

    #[test]
    fn popup_snapshots() {
        let (mut h, id, _) = open(24, 9, words(5));
        insta::assert_snapshot!("no_selection", h.snapshot());
        popup(&mut h, id).select_next();
        popup(&mut h, id).select_next();
        h.draw();
        insta::assert_snapshot!("second_selected", h.snapshot());
    }

    #[test]
    fn long_list_snapshot_with_scrollbar() {
        let (mut h, id, _) = open(24, 24, words(40));
        popup(&mut h, id).select(Some(17));
        h.draw();
        insta::assert_snapshot!("scrolled_with_scrollbar", h.snapshot());
    }

    #[test]
    fn size_is_longest_item_plus_padding_and_at_most_16_rows() {
        let (h, id, _) = open(30, 30, vec!["a".into(), "bcdef".into(), "世界".into()]);
        let r = h.ui.float_rect(id).unwrap();
        // At least 7 for the items, and the scrollbar column.
        assert_eq!((r.x, r.y, r.width, r.height), (4, 3, 8, 3));
        let (h, id, _) = open(30, 30, words(100));
        let r = h.ui.float_rect(id).unwrap();
        // 6 + 2 padding + 1 scrollbar column; capped at 16 rows.
        assert_eq!((r.width, r.height), (9, LIST_POPUP_MAX_HEIGHT));
    }

    #[test]
    fn popup_is_clamped_to_the_screen_and_shortened_when_short_of_room() {
        let (h, id, _) = open(8, 30, vec!["a very long completion".into()]);
        assert!(h.ui.float_rect(id).unwrap().right() <= 8);
        // Only a few rows below the anchor: the box is flipped/shortened, never off-screen.
        let (h, id, _) = open(20, 6, words(40));
        let r = h.ui.float_rect(id).unwrap();
        assert!(r.bottom() <= 6, "{r:?}");
        assert!(r.height >= 1);
    }

    #[test]
    fn selection_cycles_through_none() {
        let mut p = ListPopup::<()>::new(words(3));
        assert_eq!(p.selected(), None);
        p.select_next();
        assert_eq!(p.selected_item(), Some("word00"));
        p.select_next();
        p.select_next();
        assert_eq!(p.selected(), Some(2));
        p.select_next();
        assert_eq!(p.selected(), None);
        p.select_prev();
        assert_eq!(p.selected(), Some(2));
        p.select_prev();
        p.select_prev();
        p.select_prev();
        assert_eq!(p.selected(), None);
        p.set_items(Vec::new());
        p.select_next();
        assert_eq!(p.selected(), None);
        p.select(Some(5));
        assert_eq!(p.selected(), None, "out of range selects nothing");
    }

    #[test]
    fn scrolling_keeps_one_row_between_the_selection_and_the_edge() {
        let (mut h, id, _) = open(24, 30, words(40));
        let rows = usize::from(LIST_POPUP_MAX_HEIGHT);
        assert_eq!(h.ui.float_rect(id).unwrap().height, LIST_POPUP_MAX_HEIGHT);
        // Walk down: the view starts scrolling when the selection reaches the second to last row.
        for i in 0..14 {
            popup(&mut h, id).select_next();
            h.draw();
            assert_eq!(popup(&mut h, id).selected(), Some(i));
            assert_eq!(popup(&mut h, id).top(), 0, "item {i}");
        }
        popup(&mut h, id).select_next(); // item 14: still one row left below it
        assert_eq!(popup(&mut h, id).top(), 0);
        popup(&mut h, id).select_next(); // item 15 would be on the last row: scroll by one
        assert_eq!(popup(&mut h, id).selected(), Some(15));
        assert_eq!(popup(&mut h, id).top(), 1);
        popup(&mut h, id).select_next();
        assert_eq!(popup(&mut h, id).top(), 2);
        // Near the end the view stops: the last item is shown at the bottom edge.
        popup(&mut h, id).select(Some(39));
        assert_eq!(popup(&mut h, id).top(), 40 - rows);
        h.draw();
        assert_eq!(h.lines()[3 + rows - 1].trim(), "word39");
        // Walking back up keeps one row above the selection until the very top.
        popup(&mut h, id).select(Some(30));
        let top = popup(&mut h, id).top();
        popup(&mut h, id).select(Some(top + 1));
        assert_eq!(popup(&mut h, id).top(), top);
        popup(&mut h, id).select(Some(top));
        assert_eq!(popup(&mut h, id).top(), top - 1);
        popup(&mut h, id).select(Some(0));
        assert_eq!(popup(&mut h, id).top(), 0);
    }

    #[test]
    fn wrapping_back_to_none_keeps_the_view_valid() {
        let (mut h, id, _) = open(24, 30, words(20));
        popup(&mut h, id).select(Some(19));
        popup(&mut h, id).select_next();
        assert_eq!(popup(&mut h, id).selected(), None);
        assert!(popup(&mut h, id).top() <= 20 - 16);
    }

    #[test]
    fn the_popup_never_takes_the_focus_or_the_keys() {
        let (mut h, id, check) = open(24, 9, words(5));
        assert_eq!(h.ui.focused(), Some(check));
        h.key(Key::char(' '));
        h.press(KeyCode::Down);
        h.press(KeyCode::Enter);
        assert_eq!(h.messages, ["toggled=true", "toggled=false"]);
        assert_eq!(popup(&mut h, id).selected(), None);
        assert_eq!(h.ui.focused(), Some(check));
    }

    #[test]
    fn clicking_selects_and_picks_and_the_wheel_scrolls() {
        let (mut h, id, _) = open(24, 30, words(40));
        let r = h.ui.float_rect(id).unwrap();
        h.mouse_down(r.x + 2, r.y + 3);
        assert_eq!(popup(&mut h, id).selected(), Some(3));
        assert!(h.messages.is_empty());
        h.mouse_up(r.x + 2, r.y + 3);
        assert_eq!(h.messages, ["picked 3"]);
        h.wheel(r.x + 2, r.y + 3, WheelDirection::Down, 5);
        assert_eq!(popup(&mut h, id).top(), 5);
        assert_eq!(popup(&mut h, id).selected(), Some(3));
        h.wheel(r.x + 2, r.y + 3, WheelDirection::Down, 500);
        assert_eq!(popup(&mut h, id).top(), 40 - 16);
        h.wheel(r.x + 2, r.y + 3, WheelDirection::Up, 500);
        assert_eq!(popup(&mut h, id).top(), 0);
        // The base layer stays interactive: a click on the checkbox toggles it.
        h.click(1, 0);
        assert_eq!(h.messages.last().unwrap(), "toggled=true");
    }

    #[test]
    fn dragging_the_scrollbar_scrolls_without_selecting_or_picking() {
        // 40 items in 16 rows: the button is rows 0..6 (`16 * 16 / 40 = 6`), the last page
        // starts at item 24.
        let (mut h, id, _) = open(24, 30, words(40));
        let r = h.ui.float_rect(id).unwrap();
        let bar = r.right() as u16 - 1;
        h.mouse_down(bar, r.y + 1);
        assert_eq!(
            popup(&mut h, id).top(),
            0,
            "grabbing the button does not scroll"
        );
        h.mouse_drag(bar, r.y + 5);
        // The button's top goes to row 4: the first item whose button starts there is
        // ceil(4 * 40 / 16) = 10.
        assert_eq!(popup(&mut h, id).top(), 10);
        h.mouse_drag(bar, r.y + 40); // far below the popup: the last page
        assert_eq!(popup(&mut h, id).top(), 24);
        h.mouse_up(bar, r.y + 40);
        assert_eq!(popup(&mut h, id).top(), 24);
        assert_eq!(popup(&mut h, id).selected(), None);
        assert!(h.messages.is_empty(), "a scrollbar drag picks nothing");
        h.draw();
        assert_eq!(h.lines()[usize::from(r.y)].trim_end().trim(), "word24");
        // A press on the track jumps there (the button held at its middle).
        h.mouse_down(bar, r.y);
        h.mouse_up(bar, r.y);
        assert_eq!(popup(&mut h, id).top(), 0);
        assert!(h.messages.is_empty());
    }

    #[test]
    fn the_scrollbar_column_is_always_there_and_full_while_every_item_is_visible() {
        let button = Some(Color::Rgb(0x88, 0x88, 0x88));
        let bar = |h: &Harness<String>, r: Rect| -> Vec<_> {
            (r.y..r.bottom() as u16)
                .map(|y| h.tb.style_at(r.right() as u16 - 1, y).bg)
                .collect()
        };
        let (h, id, _) = open(24, 30, words(16));
        let r = h.ui.float_rect(id).unwrap();
        assert!(bar(&h, r).iter().all(|bg| *bg == button));
        let (h, id, _) = open(24, 30, words(17));
        let r = h.ui.float_rect(id).unwrap();
        let rows = bar(&h, r);
        assert_eq!(rows[0], button);
        assert!(rows.iter().any(|bg| *bg != button), "the track shows");
    }
}
