//! [`MenuBar`]: the top menu bar and its drop-down menus.
//!
//! # Structure
//!
//! A menu bar is two widgets in the `Ui`, created together by [`add_menu_bar`]:
//!
//! - the [`MenuBar`] itself, one row of titles (` File  Edit  View  Help `) that lives in the
//!   base layout, and
//! - a [`MenuDropdown`] (internal), the drop-down list, which is the root of a **float** while a
//!   menu is open: it has to be drawn above the layout below the bar, and it owns the keyboard
//!   while the menu is open.
//!
//! They share the menus through one `Rc<RefCell<…>>` (the only such link in the widget set):
//! the items' mutable text and enabled state, which menu is open, and where the bar was drawn.
//! The returned [`MenuBarHandle`] is a clone of that link plus the two widget ids; the application
//! keeps it to open the menu (F7), to change item texts (`[ ] git blame` ↔ `[*] git blame`) and
//! to enable or disable items, all without touching the `Ui` for the latter.
//!
//! # Modality
//!
//! The Python `MenuContainer` focuses the menu bar window and shows the drop-down while it has the
//! focus; keys it does not know fall through to the window's global key bindings. Igel's
//! drop-down is a **modal float** instead (`FloatOptions::dialog()` with an anchored placement):
//! while a menu is open the keys and the mouse belong to it, the layers below receive nothing
//! (including global shortcuts, except the optional [toggle key](MenuBarHandle::set_toggle_key),
//! which closes it), and closing it restores the focus the application had before. A modal float
//! was chosen because "a click anywhere else closes the menu" then needs no help from the
//! widgets underneath: the `Ui` delivers the click to the drop-down, which closes itself
//! ([`Widget::wants_outside_mouse`]) — and the click does not also activate whatever was under
//! the pointer, as in desktop menus.

use std::cell::RefCell;
use std::rc::Rc;

use crate::buffer::{Buffer, Rect};
use crate::key::{Key, KeyCode};
use crate::layout::{Axis, Dimension};
use crate::mouse::{MouseButton, MouseEvent, MouseKind};
use crate::text::str_width;
use crate::ui::Ui;
use crate::widget::{
    EventCtx, EventResult, FloatOptions, InputEvent, LayoutQuery, Placement, RenderCtx, Widget,
    WidgetId,
};

use super::{draw_shadow, put, shadow_rects, to_u16, width_u16};

/// The marker drawn before the selected item (the Python menu shows it so that the selection is
/// visible without colours).
const MARKER: &str = "·";

/// One entry of a [`Menu`]: an action or a separator.
#[derive(Clone, Debug)]
pub struct MenuItem<M> {
    kind: ItemKind<M>,
}

#[derive(Clone, Debug)]
enum ItemKind<M> {
    Action {
        label: String,
        shortcut: Option<String>,
        message: M,
        enabled: bool,
    },
    Separator,
}

impl<M> MenuItem<M> {
    /// An action: choosing it emits `message`.
    pub fn action(label: &str, message: M) -> MenuItem<M> {
        MenuItem {
            kind: ItemKind::Action {
                label: label.to_owned(),
                shortcut: None,
                message,
                enabled: true,
            },
        }
    }

    /// A horizontal rule. It cannot be selected.
    pub fn separator() -> MenuItem<M> {
        MenuItem {
            kind: ItemKind::Separator,
        }
    }

    /// Shows `text` (for instance `Ctrl+S`) right-aligned in the item.
    #[must_use]
    pub fn shortcut(mut self, text: &str) -> MenuItem<M> {
        if let ItemKind::Action { shortcut, .. } = &mut self.kind {
            *shortcut = Some(text.to_owned());
        }
        self
    }

    /// Makes the action disabled: it is shown, skipped by Up/Down, and cannot be chosen.
    #[must_use]
    pub fn disabled(mut self) -> MenuItem<M> {
        self.set_enabled(false);
        self
    }

    /// Whether this is a separator.
    pub fn is_separator(&self) -> bool {
        matches!(self.kind, ItemKind::Separator)
    }

    /// Whether the item can be selected and chosen (an enabled action).
    pub fn is_enabled(&self) -> bool {
        matches!(self.kind, ItemKind::Action { enabled: true, .. })
    }

    /// Enables or disables an action (a separator ignores it).
    pub fn set_enabled(&mut self, enabled: bool) {
        if let ItemKind::Action { enabled: e, .. } = &mut self.kind {
            *e = enabled;
        }
    }

    /// The label of an action.
    pub fn label(&self) -> Option<&str> {
        match &self.kind {
            ItemKind::Action { label, .. } => Some(label),
            ItemKind::Separator => None,
        }
    }

    /// Changes the label of an action (the menu resizes with it).
    pub fn set_label(&mut self, text: &str) {
        if let ItemKind::Action { label, .. } = &mut self.kind {
            *label = text.to_owned();
        }
    }

    /// The width of the label plus the shortcut (and the two cells between them).
    fn text_width(&self) -> usize {
        match &self.kind {
            ItemKind::Action {
                label, shortcut, ..
            } => str_width(label) + shortcut.as_ref().map_or(0, |s| 2 + str_width(s)),
            ItemKind::Separator => 0,
        }
    }
}

/// A titled list of items.
#[derive(Clone, Debug)]
pub struct Menu<M> {
    title: String,
    items: Vec<MenuItem<M>>,
}

impl<M> Menu<M> {
    /// An empty menu called `title`.
    pub fn new(title: &str) -> Menu<M> {
        Menu {
            title: title.to_owned(),
            items: Vec::new(),
        }
    }

    /// Appends an item.
    #[must_use]
    pub fn item(mut self, item: MenuItem<M>) -> Menu<M> {
        self.items.push(item);
        self
    }

    /// Appends a separator.
    #[must_use]
    pub fn separator(self) -> Menu<M> {
        self.item(MenuItem::separator())
    }

    /// The title shown in the bar.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The items.
    pub fn items(&self) -> &[MenuItem<M>] {
        &self.items
    }

    /// The width of the widest item text: the drop-down is 6 cells wider.
    fn text_width(&self) -> usize {
        self.items
            .iter()
            .map(MenuItem::text_width)
            .max()
            .unwrap_or(0)
    }
}

/// What the bar and the drop-down share.
struct Model<M> {
    menus: Vec<Menu<M>>,
    /// The menu whose drop-down is open.
    open: Option<usize>,
    /// The selected item of the open menu.
    selected: Option<usize>,
    /// Where the bar was drawn last.
    bar: Rect,
    toggle_key: Option<Key>,
    close_message: Option<M>,
}

type Shared<M> = Rc<RefCell<Model<M>>>;

impl<M> Model<M> {
    /// The offset of title `i` from the left edge of the bar: titles are drawn as ` Title `.
    fn title_offset(&self, i: usize) -> u16 {
        self.menus[..i]
            .iter()
            .map(|m| width_u16(&m.title).saturating_add(2))
            .fold(0, u16::saturating_add)
    }

    /// The title under the bar column `x` (relative to the bar).
    fn title_at(&self, x: u16) -> Option<usize> {
        (0..self.menus.len()).find(|&i| {
            let start = self.title_offset(i);
            x >= start && x < start.saturating_add(width_u16(&self.menus[i].title) + 2)
        })
    }

    /// The first selectable item after (`forward`) or before `from`, or the first/last one when
    /// there is no `from`.
    fn step(&self, menu: usize, from: Option<usize>, forward: bool) -> Option<usize> {
        let items = &self.menus.get(menu)?.items;
        let candidates: Vec<usize> = match (from, forward) {
            (None, true) => (0..items.len()).collect(),
            (Some(i), true) => (i + 1..items.len()).collect(),
            (None, false) => (0..items.len()).rev().collect(),
            (Some(i), false) => (0..i.min(items.len())).rev().collect(),
        };
        candidates.into_iter().find(|&i| items[i].is_enabled())
    }

    fn open_options(&self, menu: usize) -> FloatOptions {
        FloatOptions::dialog().with_placement(Placement::Anchored {
            x: self.bar.x.saturating_add(self.title_offset(menu)),
            y: self.bar.y,
        })
    }

    fn message_of(&self, menu: usize, item: usize) -> Option<M>
    where
        M: Clone,
    {
        match &self.menus.get(menu)?.items.get(item)?.kind {
            ItemKind::Action {
                message,
                enabled: true,
                ..
            } => Some(message.clone()),
            _ => None,
        }
    }
}

/// The row of menu titles. Create it with [`add_menu_bar`].
///
/// A click on a title opens its drop-down; everything else about using the menu (keys, choosing
/// an item, closing it) is handled by the drop-down (see [`add_menu_bar`] and [`MenuBarHandle`]).
/// Style classes: `menu-bar` for the bar, `menu-bar.selected-item` for the open menu's title.
pub struct MenuBar<M> {
    model: Shared<M>,
    dropdown: WidgetId,
}

impl<M: Clone + 'static> Widget<M> for MenuBar<M> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let normal = ctx.style("class:menu-bar");
        let selected = ctx.style("class:menu-bar class:menu-bar.selected-item");
        buf.fill(area, normal);
        let mut model = self.model.borrow_mut();
        model.bar = area;
        let mut x = area.x;
        for (i, menu) in model.menus.iter().enumerate() {
            let style = if model.open == Some(i) {
                selected
            } else {
                normal
            };
            x = put(buf, area, x, area.y, &format!(" {} ", menu.title), style);
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let InputEvent::Mouse(m) = event else {
            return EventResult::Ignored;
        };
        let area = ctx.area();
        match m.kind {
            MouseKind::Down(MouseButton::Left) if m.y == area.y => {
                let mut model = self.model.borrow_mut();
                let title = m.x.checked_sub(area.x).and_then(|x| model.title_at(x));
                let Some(i) = title.filter(|&i| !model.menus[i].items.is_empty()) else {
                    return EventResult::Ignored;
                };
                model.bar = area;
                model.open = Some(i);
                model.selected = None;
                ctx.open_float(self.dropdown, model.open_options(i));
                EventResult::Handled
            }
            // The release of the click that opened the menu.
            MouseKind::Up(MouseButton::Left) => EventResult::Handled,
            _ => EventResult::Ignored,
        }
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => Dimension::fill(),
            Axis::Vertical => Dimension::fixed(1),
        }
    }
}

/// The drop-down list of the open menu (the root of the float). Internal: use [`add_menu_bar`].
pub struct MenuDropdown<M> {
    model: Shared<M>,
}

impl<M: Clone + 'static> MenuDropdown<M> {
    /// Re-opens the drop-down at another menu: close and open again at the new anchor (the `Ui`
    /// keeps the previous focus through both steps).
    fn switch_to(&self, menu: usize, select_first: bool, ctx: &mut EventCtx<'_, M>) {
        let mut model = self.model.borrow_mut();
        model.open = Some(menu);
        model.selected = if select_first {
            model.step(menu, None, true)
        } else {
            None
        };
        let options = model.open_options(menu);
        ctx.close_enclosing_float();
        ctx.open_float(ctx.id(), options);
    }

    fn has_items(&self, menu: usize) -> bool {
        self.model
            .borrow()
            .menus
            .get(menu)
            .is_some_and(|m| !m.items.is_empty())
    }

    fn activate(&self, menu: usize, item: usize, ctx: &mut EventCtx<'_, M>) {
        let message = self.model.borrow().message_of(menu, item);
        if let Some(message) = message {
            ctx.emit(message);
            ctx.close_enclosing_float();
        }
    }

    fn key(&mut self, key: Key, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let (open, selected, count, toggle) = {
            let m = self.model.borrow();
            (m.open, m.selected, m.menus.len(), m.toggle_key)
        };
        let Some(menu) = open else {
            return EventResult::Ignored;
        };
        if toggle == Some(key) {
            ctx.close_enclosing_float();
            return EventResult::Handled;
        }
        let ctrl = |c: char| key == Key::ctrl(KeyCode::Char(c));
        match key.code {
            KeyCode::Down if key.mods.is_empty() => {
                let mut m = self.model.borrow_mut();
                if let Some(next) = m.step(menu, selected, true) {
                    m.selected = Some(next);
                }
            }
            KeyCode::Up if key.mods.is_empty() => {
                let mut m = self.model.borrow_mut();
                // Past the first item the selection returns to the title.
                let previous = selected.and_then(|_| m.step(menu, selected, false));
                m.selected = previous;
            }
            KeyCode::Left if key.mods.is_empty() => match selected {
                // With an item selected, Left first returns to the title (as the Python menu).
                Some(_) => self.model.borrow_mut().selected = None,
                None => {
                    let previous = (0..menu).rev().find(|&i| self.has_items(i));
                    if let Some(i) = previous {
                        self.switch_to(i, false, ctx);
                    }
                }
            },
            KeyCode::Right if key.mods.is_empty() => {
                // From an item, Right enters the next menu's first item; from a title it just
                // moves to the next title. Menus without items are skipped.
                let next = (menu + 1..count).find(|&i| self.has_items(i));
                if let Some(i) = next {
                    self.switch_to(i, selected.is_some(), ctx);
                }
            }
            KeyCode::Enter if key.mods.is_empty() => {
                if let Some(item) = selected {
                    self.activate(menu, item, ctx);
                }
            }
            KeyCode::Esc | KeyCode::Backspace if key.mods.is_empty() => self.leave(selected, ctx),
            KeyCode::Char(_) if ctrl('c') || ctrl('g') => self.leave(selected, ctx),
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    /// Esc: one level back (item → title), then out of the menu.
    fn leave(&self, selected: Option<usize>, ctx: &mut EventCtx<'_, M>) {
        if selected.is_some() {
            self.model.borrow_mut().selected = None;
        } else {
            ctx.close_enclosing_float();
        }
    }

    fn mouse(&mut self, m: &MouseEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let area = ctx.area();
        let Some(menu) = self.model.borrow().open else {
            return EventResult::Ignored;
        };
        if !area.contains(m.x, m.y) {
            // The shadow is part of the menu: clicking it does nothing.
            let (right, bottom) = (area.right(), area.bottom());
            let on_shadow = (u32::from(m.x) == right && m.y > area.y && u32::from(m.y) <= bottom)
                || (u32::from(m.y) == bottom && m.x > area.x && u32::from(m.x) <= right);
            if on_shadow {
                return EventResult::Handled;
            }
            return self.outside_mouse(menu, m, ctx);
        }
        // Row 0 is the top border; item `i` is on row `i + 1`; the side borders are not items.
        let in_columns = m.x > area.x && u32::from(m.x) + 1 < area.right();
        let item = (m.y > area.y && in_columns).then(|| usize::from(m.y - area.y - 1));
        let enabled = |model: &Model<M>, i: usize| {
            model.menus[menu]
                .items
                .get(i)
                .is_some_and(MenuItem::is_enabled)
        };
        match m.kind {
            MouseKind::Down(MouseButton::Left) | MouseKind::Drag(MouseButton::Left) => {
                let mut model = self.model.borrow_mut();
                if let Some(i) = item.filter(|&i| enabled(&model, i)) {
                    model.selected = Some(i);
                }
            }
            MouseKind::Up(MouseButton::Left) => {
                let hit = item.filter(|&i| enabled(&self.model.borrow(), i));
                if let Some(i) = hit {
                    self.activate(menu, i, ctx);
                }
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    /// A mouse event outside the drop-down (it is modal, so it is ours): a press on a title
    /// switches or closes, releasing elsewhere closes, everything else is swallowed.
    fn outside_mouse(
        &mut self,
        menu: usize,
        m: &MouseEvent,
        ctx: &mut EventCtx<'_, M>,
    ) -> EventResult {
        let bar = self.model.borrow().bar;
        let on_title = if bar.contains(m.x, m.y) {
            self.model.borrow().title_at(m.x - bar.x)
        } else {
            None
        };
        match m.kind {
            MouseKind::Down(MouseButton::Left) => match on_title {
                Some(i) if i == menu => ctx.close_enclosing_float(),
                Some(i) if !self.model.borrow().menus[i].items.is_empty() => {
                    self.switch_to(i, false, ctx);
                }
                _ => {}
            },
            MouseKind::Up(MouseButton::Left) if on_title.is_none() => {
                ctx.close_enclosing_float();
            }
            _ => {}
        }
        EventResult::Handled
    }
}

impl<M: Clone + 'static> Widget<M> for MenuDropdown<M> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let model = self.model.borrow();
        let Some(menu) = model.open.and_then(|i| model.menus.get(i)) else {
            return;
        };
        let plain = ctx.style("class:menu");
        let current = ctx.style("class:menu class:menu-bar.selected-item");
        let disabled = ctx.style("class:menu class:menu.disabled");
        buf.fill(area, plain);
        if area.width < 2 || area.height < 2 {
            return;
        }
        let inner = usize::from(area.width) - 2;
        let line = "─".repeat(inner);
        let last = area.y + area.height - 1;
        put(buf, area, area.x, area.y, &format!("┌{line}┐"), plain);
        put(buf, area, area.x, last, &format!("└{line}┘"), plain);

        let text_w = menu.text_width();
        for (i, item) in menu.items.iter().enumerate() {
            let y = area.y + 1 + to_u16(i);
            if y >= last {
                break;
            }
            match &item.kind {
                ItemKind::Separator => {
                    put(buf, area, area.x, y, &format!("├{line}┤"), plain);
                }
                ItemKind::Action {
                    label,
                    shortcut,
                    enabled,
                    ..
                } => {
                    let is_selected = model.selected == Some(i);
                    let style = if is_selected {
                        current
                    } else if *enabled {
                        plain
                    } else {
                        disabled
                    };
                    let marker = if is_selected { MARKER } else { " " };
                    let mut text = label.clone();
                    if let Some(shortcut) = shortcut {
                        let gap = text_w
                            .saturating_sub(str_width(&text) + str_width(shortcut))
                            .max(2);
                        text.push_str(&" ".repeat(gap));
                        text.push_str(shortcut);
                    }
                    let pad = (text_w + 1).saturating_sub(str_width(&text));
                    let row = format!(" {marker}{text}{} ", " ".repeat(pad));
                    put(buf, area, area.x, y, "│", plain);
                    buf.fill(Rect::new(area.x + 1, y, area.width - 2, 1), style);
                    put(buf, area, area.x + 1, y, &row, style);
                    put(buf, area, area.x + area.width - 1, y, "│", plain);
                }
            }
        }

        let shadows = shadow_rects(area, ctx.screen());
        draw_shadow(buf, &shadows, ctx.style("class:shadow"));
        for r in shadows {
            ctx.add_hit_rect(r);
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        match event {
            InputEvent::Key(key) => self.key(*key, ctx),
            InputEvent::Mouse(m) => self.mouse(m, ctx),
            InputEvent::Paste(_) => EventResult::Ignored,
        }
    }

    fn on_focus_changed(&mut self, focused: bool, ctx: &mut EventCtx<'_, M>) {
        if focused {
            return;
        }
        // The focus left the drop-down: the menu is closed (by any route).
        let mut model = self.model.borrow_mut();
        if model.open.take().is_some() {
            model.selected = None;
            if let Some(message) = model.close_message.clone() {
                ctx.emit(message);
            }
        }
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn wants_outside_mouse(&self) -> bool {
        true
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        let model = self.model.borrow();
        let Some(menu) = model.open.and_then(|i| model.menus.get(i)) else {
            return Dimension::zero();
        };
        match axis {
            Axis::Horizontal => Dimension::fixed(to_u16(menu.text_width() + 6)),
            Axis::Vertical => Dimension::fixed(to_u16(menu.items.len() + 2)),
        }
    }
}

/// The application's grip on a menu bar: ids of its two widgets and the shared menus.
///
/// Clones refer to the same menus.
pub struct MenuBarHandle<M> {
    /// The bar widget, to place in the layout (usually inside a [`Conditional`](crate::Conditional)
    /// or a split).
    pub bar: WidgetId,
    /// The drop-down widget (the float root; the bar opens it, the handle can too).
    pub dropdown: WidgetId,
    model: Shared<M>,
}

impl<M> Clone for MenuBarHandle<M> {
    fn clone(&self) -> Self {
        MenuBarHandle {
            bar: self.bar,
            dropdown: self.dropdown,
            model: self.model.clone(),
        }
    }
}

impl<M: Clone + 'static> MenuBarHandle<M> {
    /// Opens menu `index` as if its title had been clicked. Returns `false` if there is no such
    /// menu, it has no items, or a menu is already open.
    pub fn open(&self, ui: &mut Ui<M>, index: usize) -> bool {
        let options = {
            let mut model = self.model.borrow_mut();
            if model.open.is_some() || model.menus.get(index).is_none_or(|m| m.items.is_empty()) {
                return false;
            }
            model.open = Some(index);
            model.selected = None;
            model.open_options(index)
        };
        if ui.open_float(self.dropdown, options) {
            true
        } else {
            self.model.borrow_mut().open = None;
            false
        }
    }

    /// Closes the open menu (the focus returns to where it was). Returns whether one was open.
    pub fn close(&self, ui: &mut Ui<M>) -> bool {
        ui.close_float(self.dropdown)
    }

    /// Opens the first menu, or closes the open one: the F7 behaviour.
    pub fn toggle(&self, ui: &mut Ui<M>) {
        if !self.close(ui) {
            self.open(ui, 0);
        }
    }

    /// Whether a menu is open.
    pub fn is_open(&self, ui: &Ui<M>) -> bool {
        ui.is_float_open(self.dropdown)
    }

    /// The open menu and its selected item.
    pub fn state(&self) -> (Option<usize>, Option<usize>) {
        let m = self.model.borrow();
        (m.open, m.selected)
    }

    /// A key that closes the open menu (F7, so that it toggles). Without it that key is ignored
    /// while the menu is open.
    pub fn set_toggle_key(&self, key: Option<Key>) {
        self.model.borrow_mut().toggle_key = key;
    }

    /// A message emitted whenever a menu closes, whatever the reason (after the chosen item's own
    /// message, if there was one). The application hides the bar again with it.
    pub fn set_close_message(&self, message: Option<M>) {
        self.model.borrow_mut().close_message = message;
    }

    /// The label of item `item` of menu `menu`.
    pub fn item_label(&self, menu: usize, item: usize) -> Option<String> {
        let m = self.model.borrow();
        m.menus
            .get(menu)?
            .items
            .get(item)?
            .label()
            .map(str::to_owned)
    }

    /// Changes the label of an action, e.g. `[ ] git blame` to `[*] git blame`. Returns whether
    /// the item exists.
    pub fn set_item_label(&self, menu: usize, item: usize, text: &str) -> bool {
        self.with_item(menu, item, |i| i.set_label(text))
    }

    /// Enables or disables an action. Returns whether the item exists.
    pub fn set_item_enabled(&self, menu: usize, item: usize, enabled: bool) -> bool {
        self.with_item(menu, item, |i| i.set_enabled(enabled))
    }

    fn with_item(&self, menu: usize, item: usize, f: impl FnOnce(&mut MenuItem<M>)) -> bool {
        let mut m = self.model.borrow_mut();
        match m.menus.get_mut(menu).and_then(|m| m.items.get_mut(item)) {
            Some(i) => {
                f(i);
                true
            }
            None => false,
        }
    }
}

/// Adds a menu bar to the `Ui`: returns the handle holding the bar widget (to put in the layout)
/// and the drop-down widget (opened as a float by the bar and by [`MenuBarHandle::open`]).
pub fn add_menu_bar<M: Clone + 'static>(ui: &mut Ui<M>, menus: Vec<Menu<M>>) -> MenuBarHandle<M> {
    let model = Rc::new(RefCell::new(Model {
        menus,
        open: None,
        selected: None,
        bar: Rect::default(),
        toggle_key: None,
        close_message: None,
    }));
    let dropdown = ui.add(MenuDropdown {
        model: model.clone(),
    });
    let bar = ui.add(MenuBar {
        model: model.clone(),
        dropdown,
    });
    MenuBarHandle {
        bar,
        dropdown,
        model,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::HSplit;
    use crate::widgets::testutil::Harness;
    use crate::widgets::{Checkbox, Label};

    fn menus() -> Vec<Menu<String>> {
        let item = |label: &str, msg: &str| MenuItem::action(label, msg.to_owned());
        vec![
            Menu::new("File")
                .item(item("Save", "save").shortcut("Ctrl+S"))
                .separator()
                .item(item("Restore from git", "restore").shortcut("Ctrl+G"))
                .item(item("Locked", "locked").disabled())
                .separator()
                .item(item("Exit", "exit").shortcut("Esc")),
            Menu::new("Edit")
                .item(item("Undo", "undo").shortcut("Ctrl+Z"))
                .item(item("Redo", "redo").shortcut("Ctrl+Y")),
            Menu::new("View").item(item("[ ] git blame", "blame").shortcut("Ctrl+B")),
            Menu::new("Empty"),
            Menu::new("Help").item(item("About", "about")),
        ]
    }

    struct Fixture {
        h: Harness<String>,
        menu: MenuBarHandle<String>,
        check: WidgetId,
    }

    fn fixture() -> Fixture {
        let mut h = Harness::<String>::new(40, 14);
        let menu = add_menu_bar(&mut h.ui, menus());
        let check =
            h.ui.add(Checkbox::new("base").on_toggle(|on| format!("base={on}")));
        let text =
            h.ui.add(Label::new(&"base layer text, base layer text\n".repeat(14)));
        let root = h.ui.add(
            HSplit::new()
                .child(menu.bar, Dimension::fixed(1))
                .child(check, Dimension::fixed(1))
                .child(text, Dimension::fill()),
        );
        h.ui.set_root(root);
        h.draw();
        Fixture { h, menu, check }
    }

    impl Fixture {
        fn open(&mut self, index: usize) {
            assert!(self.menu.open(&mut self.h.ui, index));
            self.h.draw();
        }

        fn rect(&self) -> Rect {
            self.h.ui.float_rect(self.menu.dropdown).unwrap()
        }

        fn selected(&self) -> Option<usize> {
            self.menu.state().1
        }
    }

    #[test]
    fn bar_and_dropdown_snapshots() {
        let mut f = fixture();
        insta::assert_snapshot!("closed", f.h.snapshot());
        f.open(0);
        insta::assert_snapshot!("file_open_no_selection", f.h.snapshot());
        f.h.press(KeyCode::Down);
        f.h.press(KeyCode::Down);
        insta::assert_snapshot!("file_second_item_selected", f.h.snapshot());
    }

    #[test]
    fn up_down_skip_separators_and_disabled_items() {
        let mut f = fixture();
        f.open(0);
        assert_eq!(f.selected(), None);
        f.h.press(KeyCode::Down);
        assert_eq!(f.selected(), Some(0));
        f.h.press(KeyCode::Down);
        assert_eq!(f.selected(), Some(2), "the separator is skipped");
        f.h.press(KeyCode::Down);
        assert_eq!(
            f.selected(),
            Some(5),
            "the disabled item and the separator are skipped"
        );
        f.h.press(KeyCode::Down);
        assert_eq!(f.selected(), Some(5), "no wrap past the last item");
        f.h.press(KeyCode::Up);
        assert_eq!(f.selected(), Some(2));
        f.h.press(KeyCode::Up);
        assert_eq!(f.selected(), Some(0));
        f.h.press(KeyCode::Up);
        assert_eq!(
            f.selected(),
            None,
            "Up from the first item returns to the title"
        );
        assert!(f.menu.is_open(&f.h.ui));
    }

    #[test]
    fn enter_activates_emits_closes_and_restores_the_focus() {
        let mut f = fixture();
        let before = f.h.ui.focused();
        assert_eq!(before, Some(f.check));
        f.open(0);
        assert_ne!(f.h.ui.focused(), before);
        f.h.press(KeyCode::Enter);
        assert!(f.h.messages.is_empty(), "Enter on a title does nothing");
        f.h.press(KeyCode::Down);
        f.h.press(KeyCode::Enter);
        assert_eq!(f.h.messages, ["save"]);
        assert!(!f.menu.is_open(&f.h.ui));
        assert_eq!(f.h.ui.focused(), before);
        assert_eq!(f.menu.state(), (None, None));
    }

    #[test]
    fn left_right_switch_menus_like_the_python_menu() {
        let mut f = fixture();
        f.open(1);
        f.h.press(KeyCode::Left);
        assert_eq!(f.menu.state(), (Some(0), None));
        f.h.press(KeyCode::Left);
        assert_eq!(f.menu.state(), (Some(0), None), "no wrap");
        f.h.press(KeyCode::Right);
        f.h.press(KeyCode::Right);
        assert_eq!(f.menu.state().0, Some(2));
        // The next menu is drawn at its own title.
        let title_x = (" File ".len() + " Edit ".len()) as u16;
        assert_eq!(f.rect().x, title_x);
        assert_eq!(f.rect().y, 1);
        // With an item selected, Right enters the next menu's first item and Left goes back to
        // the title row.
        f.h.press(KeyCode::Down);
        assert_eq!(f.selected(), Some(0));
        f.h.press(KeyCode::Right);
        assert_eq!(
            f.menu.state(),
            (Some(4), Some(0)),
            "the empty menu is skipped by Right"
        );
        f.h.press(KeyCode::Left);
        assert_eq!(f.menu.state(), (Some(4), None));
        f.h.press(KeyCode::Left);
        assert_eq!(f.menu.state(), (Some(2), None), "and by Left");
        // Still the same float: focus was never lost to the base layer.
        assert!(f.menu.is_open(&f.h.ui));
        f.h.key(Key::char(' '));
        assert!(
            f.h.messages.is_empty(),
            "the base checkbox did not get the key"
        );
    }

    #[test]
    fn esc_goes_back_one_level_then_closes() {
        let mut f = fixture();
        f.open(0);
        f.h.press(KeyCode::Down);
        f.h.press(KeyCode::Esc);
        assert_eq!(f.menu.state(), (Some(0), None));
        f.h.press(KeyCode::Esc);
        assert!(!f.menu.is_open(&f.h.ui));
        assert_eq!(f.h.ui.focused(), Some(f.check));
        f.open(0);
        f.h.ctrl('g');
        assert!(!f.menu.is_open(&f.h.ui));
        f.open(0);
        f.h.press(KeyCode::Backspace);
        assert!(!f.menu.is_open(&f.h.ui));
    }

    #[test]
    fn toggle_key_and_close_message() {
        let mut f = fixture();
        f.menu.set_toggle_key(Some(Key::plain(KeyCode::F(7))));
        f.menu.set_close_message(Some("menu-closed".to_owned()));
        f.menu.toggle(&mut f.h.ui);
        f.h.draw();
        assert!(f.menu.is_open(&f.h.ui));
        f.h.press(KeyCode::F(7));
        assert!(!f.menu.is_open(&f.h.ui));
        assert_eq!(f.h.messages, ["menu-closed"]);
        // Activating emits the item's message first, then the close message.
        f.h.messages.clear();
        f.menu.toggle(&mut f.h.ui);
        f.h.press(KeyCode::Down);
        f.h.press(KeyCode::Enter);
        assert_eq!(f.h.messages, ["save", "menu-closed"]);
        // Closing through the API also reports it.
        f.h.messages.clear();
        f.menu.toggle(&mut f.h.ui);
        f.h.draw();
        assert!(f.menu.close(&mut f.h.ui));
        f.h.draw();
        assert_eq!(f.h.messages, ["menu-closed"]);
        // Other function keys do nothing.
        f.menu.toggle(&mut f.h.ui);
        f.h.press(KeyCode::F(3));
        assert!(f.menu.is_open(&f.h.ui));
    }

    #[test]
    fn clicking_titles_opens_switches_and_toggles() {
        let mut f = fixture();
        f.h.click(2, 0); // " File "
        assert_eq!(f.menu.state(), (Some(0), None));
        assert!(f.menu.is_open(&f.h.ui));
        f.h.click(8, 0); // " Edit "
        assert_eq!(f.menu.state(), (Some(1), None));
        assert!(f.menu.is_open(&f.h.ui));
        f.h.click(8, 0); // the open title again closes
        assert!(!f.menu.is_open(&f.h.ui));
        assert_eq!(f.h.ui.focused(), Some(f.check));
        // A title without items does not open; empty space on the bar does nothing.
        f.h.click(" File  Edit  View ".len() as u16 + 2, 0);
        assert!(!f.menu.is_open(&f.h.ui));
        f.h.click(38, 0);
        assert!(!f.menu.is_open(&f.h.ui));
        assert!(f.h.messages.is_empty());
    }

    #[test]
    fn clicking_an_item_activates_it_on_release() {
        let mut f = fixture();
        f.h.click(2, 0);
        let r = f.rect();
        // Item 2 is on row y + 1 + 2.
        f.h.mouse_down(r.x + 3, r.y + 3);
        assert_eq!(f.selected(), Some(2));
        assert!(f.h.messages.is_empty());
        f.h.mouse_up(r.x + 3, r.y + 3);
        assert_eq!(f.h.messages, ["restore"]);
        assert!(!f.menu.is_open(&f.h.ui));
        assert_eq!(f.h.ui.focused(), Some(f.check));
    }

    #[test]
    fn clicking_separators_disabled_items_and_borders_does_nothing() {
        let mut f = fixture();
        f.h.click(2, 0);
        let r = f.rect();
        for row in [2, 4, 0, 7] {
            // separator, disabled item, top border, bottom border
            f.h.click(r.x + 3, r.y + row);
        }
        f.h.click(r.x, r.y + 3); // left border
        assert!(f.h.messages.is_empty(), "{:?}", f.h.messages);
        assert!(f.menu.is_open(&f.h.ui));
        // The shadow belongs to the menu as well.
        f.h.click(r.right() as u16, r.y + 3);
        assert!(f.menu.is_open(&f.h.ui));
        assert!(f.h.messages.is_empty());
    }

    #[test]
    fn clicking_elsewhere_closes_without_reaching_what_is_underneath() {
        let mut f = fixture();
        f.h.click(2, 0);
        f.h.click(35, 1); // the base checkbox row, right of the checkbox and the menu
        assert!(!f.menu.is_open(&f.h.ui));
        assert!(
            f.h.messages.is_empty(),
            "the checkbox was not toggled by that click"
        );
        assert_eq!(f.h.ui.focused(), Some(f.check));
        // Also on plain text and outside everything.
        f.h.click(2, 0);
        f.h.click(30, 12);
        assert!(!f.menu.is_open(&f.h.ui));
        // The base layer works again.
        f.h.key(Key::char(' '));
        assert_eq!(f.h.messages, ["base=true"]);
    }

    #[test]
    fn mutable_item_text_changes_the_menu() {
        let mut f = fixture();
        assert_eq!(f.menu.item_label(2, 0).as_deref(), Some("[ ] git blame"));
        f.open(2);
        let before = f.rect();
        assert!(f.menu.set_item_label(2, 0, "[*] git blame"));
        f.h.draw();
        assert!(f.h.text().contains("[*] git blame"));
        assert_eq!(f.rect(), before, "same width");
        assert!(
            f.menu
                .set_item_label(2, 0, "[*] git blame, a much longer label")
        );
        f.h.draw();
        assert!(
            f.rect().width > before.width,
            "the menu grows with its longest item"
        );
        assert!(!f.menu.set_item_label(2, 7, "x"));
        assert!(!f.menu.set_item_label(9, 0, "x"));
    }

    #[test]
    fn items_can_be_disabled_and_enabled_later() {
        let mut f = fixture();
        f.menu.set_item_enabled(0, 0, false);
        f.open(0);
        f.h.press(KeyCode::Down);
        assert_eq!(f.selected(), Some(2), "Save is disabled now");
        f.menu.set_item_enabled(0, 3, true);
        f.h.press(KeyCode::Down);
        assert_eq!(f.selected(), Some(3));
    }

    #[test]
    fn dropdown_stays_on_screen_near_the_right_edge() {
        let mut f = fixture();
        f.open(4); // " Help " at x = 29, "About" menu is 11 wide
        let r = f.rect();
        assert!(r.right() <= 40, "{r:?}");
        let mut f = fixture();
        f.h.resize(33, 14);
        f.open(4);
        let r = f.rect();
        assert!(r.right() <= 33, "{r:?}");
    }

    #[test]
    fn open_refuses_empty_menus_unknown_indexes_and_double_opening() {
        let mut f = fixture();
        assert!(!f.menu.open(&mut f.h.ui, 3));
        assert!(!f.menu.open(&mut f.h.ui, 17));
        assert!(f.menu.open(&mut f.h.ui, 0));
        assert!(!f.menu.open(&mut f.h.ui, 1));
        assert_eq!(f.menu.state().0, Some(0));
    }
}
