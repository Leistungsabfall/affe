//! [`Ui`]: the retained widget tree, focus manager, float layer and mouse router.
//!
//! ```text
//!   Ui ── slots: arena of widgets addressed by WidgetId (index + generation)
//!      ├─ root:   the base layout (usually an HSplit/VSplit tree)
//!      ├─ floats: a stack of overlays (dialogs, popups), drawn after the base in z order
//!      ├─ focus:  one focused widget, plus the focus scope rules below
//!      └─ hits:   the rectangles recorded during the previous render, for the mouse
//! ```
//!
//! # Ownership
//!
//! The `Ui` owns every widget (`Box<dyn Widget<M>>`) in an arena; widgets refer to each other only
//! by [`WidgetId`]. Build the tree bottom-up (create the children, then the container holding
//! their ids), then [`Ui::set_root`]. Parent links are derived from [`Widget::children`] and
//! recomputed lazily, so containers may be changed through [`Ui::get_mut`] at any time.
//! [`Ui::get`]/[`Ui::get_mut`] downcast to the concrete widget type for application code.
//!
//! # Focus
//!
//! At most one widget is focused. The **Tab order** is the document order of the visible, focusable
//! widgets of the *focus scope* (depth-first, children in [`Widget::focus_children`] order, which
//! a split can override with [`HSplit::focus_order`](crate::widget::HSplit::focus_order)). Tab and
//! Shift+Tab (`BackTab`) cycle through it with wraparound, *after* the focused widget and its
//! ancestors had the chance to use the key (a text editor consumes Tab itself; a toolbar button
//! ignores it).
//!
//! The **focus scope** is the topmost modal float, if any, otherwise the base layout. Focus can
//! only move to widgets in the scope or in non-modal floats above it ([`Ui::focus`] refuses
//! others). Opening a float that takes focus remembers the previously focused widget in the float's
//! entry; [`Ui::close_float`] restores it (a *focus stack* in effect: each float holds the focus to
//! return to). If the remembered widget has become hidden or was removed, focus moves to the next
//! focusable widget after it in document order (wrapping), and to the first focusable widget of the
//! scope if it cannot be located. Whenever the focused widget stops being focusable or visible
//! (a [`Conditional`] was hidden, a widget was removed) the same rule
//! moves the focus on.
//!
//! # Keyboard routing
//!
//! 1. Non-modal floats above the topmost modal float (all of them if there is no modal float), top
//!    first, get the first refusal: their *root* widget's `handle_event` runs.
//! 2. The focused widget (or the scope root if nothing is focused) handles the event, then its
//!    parent, and so on up to the root of its layer, until one returns
//!    [`EventResult::Handled`].
//! 3. If the scope is the base layout (no modal float), the fallback set with
//!    [`Ui::set_fallback`] runs: the place for application-wide keys.
//! 4. Tab / Shift+Tab move the focus (see [`Ui::set_tab_navigation`]).
//!
//! A modal float therefore captures the keyboard: neither the base layer nor the fallback ever see
//! the event.
//!
//! # Mouse routing
//!
//! Every widget drawn in a frame records its rectangle, in drawing order, so later (higher) widgets
//! shadow earlier ones; floats come after the base layout, and children after their parents. A mouse
//! event is tested against the rectangles of the **previous** render: the topmost one containing the
//! pointer names the target, and the event bubbles from it to its ancestors until handled.
//!
//! - If a modal float is open, events whose target is not in it (or in a popup above it) are
//!   swallowed: clicks outside a dialog do nothing.
//! - A handled *button press* **captures** the mouse: the widget that handled it receives all
//!   following drag/up events wherever the pointer is, until the button is released.
//! - Clicking focuses the nearest focusable widget at or above the target, on mouse down, on mouse
//!   up (the default, like the Python `focus_on_click`) or never: [`FocusOnClick`]. Focus changes
//!   before the widget sees the event, so requests the widget makes in response win.
//! - Wheel events are routed like any other, without capture and without focusing.
//!
//! # Event loop
//!
//! `Ui<M>` implements [`App`] (with no user events) so it plugs into the
//! [`EventLoop`](crate::event::EventLoop) directly. Applications that need their own state or user
//! events wrap a `Ui` and call [`Ui::dispatch`] and [`Ui::render`] themselves.

use crate::buffer::{Buffer, Rect};
use crate::event::{App, Event};
use crate::key::{Key, KeyCode, Modifiers};
use crate::layout::{Axis, Dimension, anchor_popup, center_in};
use crate::mouse::{MouseEvent, MouseKind};
use crate::style::{Style, Stylesheet};
use crate::widget::{
    Conditional, EventCtx, EventResult, FloatFocus, FloatOptions, HitEntry, InputEvent,
    LayoutQuery, Placement, RenderCtx, Request, Widget, WidgetId,
};

/// Containers nested deeper than this are not traversed (a guard against accidental cycles).
const MAX_DEPTH: usize = 64;

/// When a mouse click moves the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FocusOnClick {
    /// When a button is pressed.
    Down,
    /// When a button is released (the default, as in the Python editor).
    #[default]
    Up,
    /// Never: clicks do not move the focus.
    Never,
}

struct Node<M> {
    widget: Box<dyn Widget<M>>,
    parent: Option<WidgetId>,
    /// Where the widget was drawn in the previous render (empty if it was not drawn).
    rect: Rect,
}

struct Slot<M> {
    generation: u32,
    node: Option<Node<M>>,
}

/// An open float.
struct FloatEntry {
    root: WidgetId,
    options: FloatOptions,
    /// The widget to focus again when the float closes (set when the float took focus).
    restore_focus: Option<WidgetId>,
    /// The last known menu-anchor cell for [`Placement::Cursor`].
    anchor: Option<(u16, u16)>,
    /// Where the float was drawn in the previous render.
    rect: Rect,
}

fn node_in<M: 'static>(slots: &[Slot<M>], id: WidgetId) -> Option<&Node<M>> {
    let slot = slots.get(id.index as usize)?;
    if slot.generation == id.generation {
        slot.node.as_ref()
    } else {
        None
    }
}

/// The read-only view of the arena handed to layout code.
struct View<'a, M> {
    slots: &'a [Slot<M>],
}

impl<M: 'static> LayoutQuery for View<'_, M> {
    fn is_visible(&self, id: WidgetId) -> bool {
        node_in(self.slots, id).is_some_and(|n| n.widget.is_visible())
    }

    fn dimension(&self, id: WidgetId, axis: Axis, cross: u16) -> Dimension {
        match node_in(self.slots, id) {
            Some(n) if n.widget.is_visible() => {
                let d = n.widget.dimension(axis, cross, self);
                Dimension::new(d.min, d.preferred, d.max, d.weight)
            }
            _ => Dimension::zero(),
        }
    }
}

type FallbackFn<M> = Box<dyn FnMut(&InputEvent, &mut Ui<M>) -> EventResult>;
type MessageFn<M> = Box<dyn FnMut(M, &mut Ui<M>)>;

/// The widget tree with focus, floats and mouse routing. See the [module documentation](self).
pub struct Ui<M = ()> {
    slots: Vec<Slot<M>>,
    free: Vec<u32>,
    root: Option<WidgetId>,
    floats: Vec<FloatEntry>,
    focused: Option<WidgetId>,
    /// The widget that was told it has the focus ([`Widget::on_focus_changed`]).
    notified_focus: Option<WidgetId>,
    links_dirty: bool,
    link_stack: Vec<WidgetId>,
    hits: Vec<HitEntry>,
    focus_chain: Vec<WidgetId>,
    capture: Option<WidgetId>,
    requests: Vec<Request<M>>,
    messages: Vec<M>,
    stylesheet: Stylesheet,
    screen: Rect,
    focus_on_click: FocusOnClick,
    tab_navigation: bool,
    quit: bool,
    redraw: bool,
    fallback: Option<FallbackFn<M>>,
    message_handler: Option<MessageFn<M>>,
}

impl<M: 'static> Default for Ui<M> {
    fn default() -> Self {
        Ui::new()
    }
}

impl<M: 'static> Ui<M> {
    /// An empty `Ui` with an empty stylesheet.
    pub fn new() -> Ui<M> {
        Ui {
            slots: Vec::new(),
            free: Vec::new(),
            root: None,
            floats: Vec::new(),
            focused: None,
            notified_focus: None,
            links_dirty: true,
            link_stack: Vec::new(),
            hits: Vec::new(),
            focus_chain: Vec::new(),
            capture: None,
            requests: Vec::new(),
            messages: Vec::new(),
            stylesheet: Stylesheet::new(),
            screen: Rect::default(),
            focus_on_click: FocusOnClick::default(),
            tab_navigation: true,
            quit: false,
            redraw: false,
            fallback: None,
            message_handler: None,
        }
    }

    // ---- configuration ------------------------------------------------------------------

    /// Replaces the stylesheet widgets resolve their styles against.
    pub fn set_stylesheet(&mut self, stylesheet: Stylesheet) {
        self.stylesheet = stylesheet;
    }

    /// The stylesheet.
    pub fn stylesheet(&self) -> &Stylesheet {
        &self.stylesheet
    }

    /// Chooses when clicks move the focus (default [`FocusOnClick::Up`]).
    pub fn set_focus_on_click(&mut self, mode: FocusOnClick) {
        self.focus_on_click = mode;
    }

    /// Enables or disables the built-in Tab / Shift+Tab focus cycling (default on).
    pub fn set_tab_navigation(&mut self, enabled: bool) {
        self.tab_navigation = enabled;
    }

    /// Sets the handler for keyboard events nobody consumed while no modal float is open (global
    /// key bindings). It receives the `Ui` and may use any of its methods.
    pub fn set_fallback(
        &mut self,
        handler: impl FnMut(&InputEvent, &mut Ui<M>) -> EventResult + 'static,
    ) {
        self.fallback = Some(Box::new(handler));
    }

    /// Sets the handler that receives the messages widgets [`emit`](EventCtx::emit), after each
    /// dispatched event. Without a handler, messages queue up until [`Ui::take_messages`].
    pub fn set_message_handler(&mut self, handler: impl FnMut(M, &mut Ui<M>) + 'static) {
        self.message_handler = Some(Box::new(handler));
    }

    // ---- the arena ---------------------------------------------------------------------

    /// Adds a widget to the arena and returns its id. It is not part of the layout until a
    /// container lists it, it is made the [root](Ui::set_root), or it is opened as a
    /// [float](Ui::open_float).
    pub fn add<W: Widget<M>>(&mut self, widget: W) -> WidgetId {
        let node = Node {
            widget: Box::new(widget),
            parent: None,
            rect: Rect::default(),
        };
        self.links_dirty = true;
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.node = Some(node);
            WidgetId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = u32::try_from(self.slots.len()).expect("too many widgets");
            self.slots.push(Slot {
                generation: 0,
                node: Some(node),
            });
            WidgetId {
                index,
                generation: 0,
            }
        }
    }

    /// Whether `id` refers to a widget that is still in the arena.
    pub fn contains(&self, id: WidgetId) -> bool {
        self.node(id).is_some()
    }

    fn node(&self, id: WidgetId) -> Option<&Node<M>> {
        node_in(&self.slots, id)
    }

    fn node_mut(&mut self, id: WidgetId) -> Option<&mut Node<M>> {
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation == id.generation {
            slot.node.as_mut()
        } else {
            None
        }
    }

    /// The widget as its concrete type, or `None` for a stale id or another type.
    pub fn get<T: Widget<M>>(&self, id: WidgetId) -> Option<&T> {
        self.node(id)?.widget.downcast_ref::<T>()
    }

    /// The widget as its concrete type, mutably. Marks the tree structure as possibly changed.
    pub fn get_mut<T: Widget<M>>(&mut self, id: WidgetId) -> Option<&mut T> {
        self.links_dirty = true;
        self.node_mut(id)?.widget.downcast_mut::<T>()
    }

    /// Removes a widget and everything below it. Floats rooted in the removed subtree are closed
    /// (restoring focus). A container that still lists a removed child skips it. Returns whether
    /// `id` existed.
    pub fn remove(&mut self, id: WidgetId) -> bool {
        if !self.contains(id) {
            return false;
        }
        let mut doomed = Vec::new();
        self.collect_subtree(id, 0, &mut doomed);

        // Close floats rooted in the doomed set first, so focus is restored to live widgets.
        let roots: Vec<WidgetId> = self
            .floats
            .iter()
            .map(|f| f.root)
            .filter(|r| doomed.contains(r))
            .collect();
        for root in roots {
            self.close_float_inner(root, false);
        }
        if self.root.is_some_and(|r| doomed.contains(&r)) {
            self.root = None;
        }
        for d in &doomed {
            if let Some(slot) = self.slots.get_mut(d.index as usize)
                && slot.generation == d.generation
                && slot.node.take().is_some()
            {
                slot.generation = slot.generation.wrapping_add(1);
                self.free.push(d.index);
            }
        }
        self.links_dirty = true;
        self.redraw = true;
        self.validate_focus();
        true
    }

    fn collect_subtree(&self, id: WidgetId, depth: usize, out: &mut Vec<WidgetId>) {
        let Some(node) = self.node(id) else { return };
        if depth > MAX_DEPTH || out.contains(&id) {
            return;
        }
        out.push(id);
        for &child in node.widget.children() {
            self.collect_subtree(child, depth + 1, out);
        }
    }

    /// Makes `id` the base layout (it fills the screen). Returns `false` for a stale id.
    pub fn set_root(&mut self, id: WidgetId) -> bool {
        if !self.contains(id) {
            return false;
        }
        self.root = Some(id);
        self.links_dirty = true;
        self.redraw = true;
        self.validate_focus();
        true
    }

    /// The base layout's root.
    pub fn root(&self) -> Option<WidgetId> {
        self.root
    }

    /// The parent of `id` as of the last event or render (floats' roots and the base root have
    /// none).
    pub fn parent(&self, id: WidgetId) -> Option<WidgetId> {
        self.node(id)?.parent
    }

    /// The rectangle `id` occupied in the previous render; empty if it was hidden, clipped away,
    /// or never drawn.
    pub fn rect(&self, id: WidgetId) -> Rect {
        self.node(id).map(|n| n.rect).unwrap_or_default()
    }

    /// Whether `id` and all its ancestors are visible and it is reachable from the base layout or
    /// an open float.
    pub fn is_visible(&self, id: WidgetId) -> bool {
        self.effectively_visible(id)
    }

    /// Shows or hides a [`Conditional`]. Returns `false` if `id` is not one. If the focused widget
    /// is hidden by this, focus moves on.
    pub fn set_visible(&mut self, id: WidgetId, visible: bool) -> bool {
        let Some(node) = self.node_mut(id) else {
            return false;
        };
        let Some(conditional) = node.widget.downcast_mut::<Conditional>() else {
            return false;
        };
        conditional.set_visible(visible);
        self.redraw = true;
        self.validate_focus();
        true
    }

    // ---- links and visibility ----------------------------------------------------------

    /// Recomputes the parent links from the containers' child lists.
    fn ensure_links(&mut self) {
        if !self.links_dirty {
            return;
        }
        self.links_dirty = false;
        for slot in &mut self.slots {
            if let Some(node) = slot.node.as_mut() {
                node.parent = None;
            }
        }
        let roots: Vec<WidgetId> = self
            .root
            .into_iter()
            .chain(self.floats.iter().map(|f| f.root))
            .collect();
        let mut stack = std::mem::take(&mut self.link_stack);
        for root in &roots {
            stack.clear();
            stack.push(*root);
            while let Some(id) = stack.pop() {
                let count = self.node(id).map_or(0, |n| n.widget.children().len());
                for i in 0..count {
                    let Some(child) = self.node(id).map(|n| n.widget.children()[i]) else {
                        break;
                    };
                    if roots.contains(&child) {
                        continue;
                    }
                    if let Some(c) = self.node_mut(child)
                        && c.parent.is_none()
                    {
                        c.parent = Some(id);
                        stack.push(child);
                    }
                }
            }
        }
        self.link_stack = stack;
    }

    /// The top of the tree `id` belongs to (following parent links).
    fn layer_root(&self, id: WidgetId) -> WidgetId {
        let mut cur = id;
        for _ in 0..=MAX_DEPTH {
            match self.node(cur).and_then(|n| n.parent) {
                Some(p) => cur = p,
                None => break,
            }
        }
        cur
    }

    fn is_layer_root(&self, id: WidgetId) -> bool {
        self.root == Some(id) || self.floats.iter().any(|f| f.root == id)
    }

    fn in_subtree(&self, id: WidgetId, ancestor: WidgetId) -> bool {
        let mut cur = Some(id);
        for _ in 0..=MAX_DEPTH {
            match cur {
                Some(c) if c == ancestor => return true,
                Some(c) => cur = self.node(c).and_then(|n| n.parent),
                None => return false,
            }
        }
        false
    }

    fn effectively_visible(&self, id: WidgetId) -> bool {
        let mut cur = Some(id);
        for _ in 0..=MAX_DEPTH {
            let Some(c) = cur else {
                return self.is_layer_root(id) || self.is_layer_root(self.layer_root(id));
            };
            let Some(node) = self.node(c) else {
                return false;
            };
            if !node.widget.is_visible() {
                return false;
            }
            cur = node.parent;
        }
        false
    }

    // ---- focus -------------------------------------------------------------------------

    /// The focused widget.
    pub fn focused(&self) -> Option<WidgetId> {
        self.focused
    }

    /// Whether `id` is the focused widget.
    pub fn is_focused(&self, id: WidgetId) -> bool {
        self.focused == Some(id)
    }

    /// Focuses `id`. Fails (returning `false`, focus unchanged) if it is stale, hidden, not
    /// focusable, or outside the focus scope (for example behind a modal float).
    pub fn focus(&mut self, id: WidgetId) -> bool {
        self.ensure_links();
        if !self.focus_ok(id) {
            return false;
        }
        if self.focused != Some(id) {
            self.focused = Some(id);
            self.redraw = true;
        }
        true
    }

    /// Moves the focus to the next widget in Tab order, wrapping around. Returns whether there is
    /// any focusable widget.
    pub fn focus_next(&mut self) -> bool {
        self.focus_step(true)
    }

    /// Moves the focus to the previous widget in Tab order, wrapping around.
    pub fn focus_prev(&mut self) -> bool {
        self.focus_step(false)
    }

    /// The Tab order: the visible, focusable widgets of the focus scope.
    pub fn tab_order(&self) -> Vec<WidgetId> {
        let Some(root) = self.primary_root() else {
            return Vec::new();
        };
        let mut all = Vec::new();
        self.collect_focus(root, true, 0, &mut all);
        all.into_iter()
            .filter_map(|(id, ok)| ok.then_some(id))
            .collect()
    }

    /// Re-checks that the focused widget is still focusable and visible, moving the focus on if
    /// not. Done automatically after every dispatched event and before every render; call it after
    /// changing widgets through [`Ui::get_mut`] when you need the answer immediately.
    pub fn validate_focus(&mut self) {
        self.ensure_links();
        self.focused = match self.focused {
            Some(f) if self.focus_ok(f) => Some(f),
            Some(f) => self.next_focusable_after(Some(f)),
            None => self.next_focusable_after(None),
        };
    }

    /// The root of the focus scope: the topmost modal float, else the base layout.
    fn primary_root(&self) -> Option<WidgetId> {
        self.floats
            .iter()
            .rev()
            .find(|f| f.options.modal)
            .map(|f| f.root)
            .or(self.root)
    }

    fn modal_index(&self) -> Option<usize> {
        self.floats.iter().rposition(|f| f.options.modal)
    }

    /// Whether widgets under the layer root `root` may hold focus or receive mouse events now.
    fn allowed_layer(&self, root: WidgetId) -> bool {
        match self.modal_index() {
            Some(m) => self.floats[m..].iter().any(|f| f.root == root),
            None => self.root == Some(root) || self.floats.iter().any(|f| f.root == root),
        }
    }

    fn focus_ok(&self, id: WidgetId) -> bool {
        self.node(id).is_some_and(|n| n.widget.is_focusable())
            && self.effectively_visible(id)
            && self.allowed_layer(self.layer_root(id))
    }

    /// Lists `id` and its descendants in focus order with "can take focus now" flags. Hidden
    /// widgets are included (flag false) so their position stays known.
    fn collect_focus(
        &self,
        id: WidgetId,
        visible: bool,
        depth: usize,
        out: &mut Vec<(WidgetId, bool)>,
    ) {
        let Some(node) = self.node(id) else { return };
        if depth > MAX_DEPTH {
            return;
        }
        let visible = visible && node.widget.is_visible();
        out.push((id, visible && node.widget.is_focusable()));
        for child in node.widget.focus_children() {
            self.collect_focus(child, visible, depth + 1, out);
        }
    }

    /// The first focusable widget under `root`.
    fn first_focusable_in(&self, root: WidgetId) -> Option<WidgetId> {
        let mut all = Vec::new();
        self.collect_focus(root, true, 0, &mut all);
        all.into_iter().find_map(|(id, ok)| ok.then_some(id))
    }

    /// The focusable widget after `stale` in the focus scope's document order (wrapping), or the
    /// first one if `stale` is unknown.
    fn next_focusable_after(&self, stale: Option<WidgetId>) -> Option<WidgetId> {
        let root = self.primary_root()?;
        let mut all = Vec::new();
        self.collect_focus(root, true, 0, &mut all);
        let start = stale.and_then(|s| all.iter().position(|(id, _)| *id == s));
        match start {
            Some(i) => (1..=all.len())
                .map(|k| all[(i + k) % all.len()])
                .find_map(|(id, ok)| ok.then_some(id)),
            None => all.into_iter().find_map(|(id, ok)| ok.then_some(id)),
        }
    }

    fn focus_step(&mut self, forward: bool) -> bool {
        self.ensure_links();
        let order = self.tab_order();
        if order.is_empty() {
            return false;
        }
        let n = order.len();
        let current = self
            .focused
            .and_then(|f| order.iter().position(|&id| id == f));
        let next = match (current, forward) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        if self.focused != Some(order[next]) {
            self.focused = Some(order[next]);
            self.redraw = true;
        }
        true
    }

    // ---- floats ------------------------------------------------------------------------

    /// Opens `root` (a widget that is not part of the base layout or another float) as a float on
    /// top of the stack of its `z` level. If the float takes focus (always for modal floats), the
    /// currently focused widget is remembered and restored by [`Ui::close_float`]. Returns `false`
    /// if `root` is stale, already open, or part of another tree.
    pub fn open_float(&mut self, root: WidgetId, options: FloatOptions) -> bool {
        self.ensure_links();
        if !self.contains(root)
            || self.is_layer_root(root)
            || self.node(root).is_some_and(|n| n.parent.is_some())
        {
            return false;
        }
        let previous = self.focused;
        let pos = self
            .floats
            .iter()
            .rposition(|f| f.options.z <= options.z)
            .map_or(0, |i| i + 1);
        self.floats.insert(
            pos,
            FloatEntry {
                root,
                options,
                restore_focus: None,
                anchor: None,
                rect: Rect::default(),
            },
        );
        self.links_dirty = true;
        self.ensure_links();

        if options.modal || options.focus != FloatFocus::Keep {
            let wanted = match options.focus {
                FloatFocus::Widget(id) if self.in_subtree(id, root) && self.focus_ok(id) => {
                    Some(id)
                }
                _ => self.first_focusable_in(root),
            };
            self.floats[pos].restore_focus = previous;
            self.focused = wanted;
        }
        self.redraw = true;
        true
    }

    /// Closes the float rooted at `root`, restoring the focus it displaced (see the module
    /// documentation). Returns whether such a float was open.
    pub fn close_float(&mut self, root: WidgetId) -> bool {
        self.close_float_inner(root, true)
    }

    fn close_float_inner(&mut self, root: WidgetId, allow_dispose: bool) -> bool {
        self.ensure_links();
        let Some(index) = self.floats.iter().position(|f| f.root == root) else {
            return false;
        };
        let focus_inside = self.focused.is_none_or(|f| self.in_subtree(f, root));
        let entry = self.floats.remove(index);
        self.links_dirty = true;
        self.redraw = true;
        if self.capture.is_some_and(|c| self.in_subtree(c, root)) {
            self.capture = None;
        }
        if focus_inside {
            self.restore_focus(entry.restore_focus);
        }
        self.validate_focus();
        if allow_dispose && entry.options.dispose_on_close {
            self.remove(root);
        }
        true
    }

    fn restore_focus(&mut self, previous: Option<WidgetId>) {
        self.ensure_links();
        self.focused = match previous {
            Some(p) if self.focus_ok(p) => Some(p),
            Some(p) => self.next_focusable_after(Some(p)),
            None => self.next_focusable_after(None),
        };
    }

    /// Whether `root` is currently open as a float.
    pub fn is_float_open(&self, root: WidgetId) -> bool {
        self.floats.iter().any(|f| f.root == root)
    }

    /// The roots of the open floats, bottom to top.
    pub fn floats(&self) -> Vec<WidgetId> {
        self.floats.iter().map(|f| f.root).collect()
    }

    /// Whether a modal float is open.
    pub fn has_modal(&self) -> bool {
        self.modal_index().is_some()
    }

    /// The rectangle the float rooted at `root` occupied in the previous render.
    pub fn float_rect(&self, root: WidgetId) -> Option<Rect> {
        self.floats.iter().find(|f| f.root == root).map(|f| f.rect)
    }

    // ---- messages and quitting -----------------------------------------------------------

    /// Queues an application message as if a widget had emitted it.
    pub fn emit(&mut self, message: M) {
        self.messages.push(message);
    }

    /// Takes the queued messages (those not already given to the message handler).
    pub fn take_messages(&mut self) -> Vec<M> {
        std::mem::take(&mut self.messages)
    }

    /// Asks the application to quit ([`App::should_quit`] becomes true).
    pub fn quit(&mut self) {
        self.quit = true;
    }

    /// Whether quitting was requested.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    // ---- requests ----------------------------------------------------------------------

    fn apply_requests(&mut self) {
        if self.requests.is_empty() {
            return;
        }
        let mut requests = std::mem::take(&mut self.requests);
        for request in requests.drain(..) {
            match request {
                Request::FocusNext => {
                    self.focus_step(true);
                }
                Request::FocusPrev => {
                    self.focus_step(false);
                }
                Request::Focus(id) => {
                    self.focus(id);
                }
                Request::OpenFloat(root, options) => {
                    self.open_float(root, options);
                }
                Request::CloseFloat(root) => {
                    self.close_float(root);
                }
                Request::CloseEnclosingFloat(from) => {
                    self.ensure_links();
                    let root = self
                        .floats
                        .iter()
                        .rev()
                        .map(|f| f.root)
                        .find(|&r| self.in_subtree(from, r));
                    if let Some(root) = root {
                        self.close_float(root);
                    }
                }
                Request::SetVisible(id, visible) => {
                    self.set_visible(id, visible);
                }
                Request::Emit(message) => self.messages.push(message),
                Request::Invalidate => {}
                Request::Quit => self.quit = true,
            }
        }
        self.requests = requests;
        self.redraw = true;
    }

    /// Calls the widget's handler and applies the requests it made.
    fn deliver(&mut self, id: WidgetId, event: &InputEvent) -> EventResult {
        let focused = self.focused == Some(id);
        let Some(slot) = self.slots.get_mut(id.index as usize) else {
            return EventResult::Ignored;
        };
        let Some(node) = slot
            .node
            .as_mut()
            .filter(|_| slot.generation == id.generation)
        else {
            return EventResult::Ignored;
        };
        let mut ctx = EventCtx {
            id,
            area: node.rect,
            focused,
            focus: self.focused,
            requests: &mut self.requests,
        };
        let result = node.widget.handle_event(event, &mut ctx);
        // The handler may have restructured the widget; re-derive links before the next step.
        self.links_dirty = true;
        self.apply_requests();
        self.ensure_links();
        result
    }

    /// Tells `id` that it gained or lost the focus and applies the requests it makes.
    fn deliver_focus(&mut self, id: WidgetId, focused: bool) {
        let Some(slot) = self.slots.get_mut(id.index as usize) else {
            return;
        };
        let Some(node) = slot
            .node
            .as_mut()
            .filter(|_| slot.generation == id.generation)
        else {
            return;
        };
        let mut ctx = EventCtx {
            id,
            area: node.rect,
            focused,
            focus: self.focused,
            requests: &mut self.requests,
        };
        node.widget.on_focus_changed(focused, &mut ctx);
        self.links_dirty = true;
        self.apply_requests();
        self.ensure_links();
    }

    /// Delivers [`Widget::on_focus_changed`] for every focus move since the last call. A hook may
    /// move the focus again; the loop is bounded in case two widgets keep passing it back.
    fn notify_focus(&mut self) {
        for _ in 0..16 {
            if self.notified_focus == self.focused {
                return;
            }
            let (old, new) = (self.notified_focus, self.focused);
            self.notified_focus = new;
            if let Some(old) = old {
                self.deliver_focus(old, false);
            }
            if let Some(new) = new
                && self.focused == Some(new)
            {
                self.deliver_focus(new, true);
            }
            self.validate_focus();
        }
        self.notified_focus = self.focused;
    }

    /// Delivers `event` to `start`, then its ancestors, until one handles it. Returns the handler.
    fn bubble(&mut self, start: WidgetId, event: &InputEvent) -> Option<WidgetId> {
        let mut cur = Some(start);
        for _ in 0..=MAX_DEPTH {
            let id = cur?;
            if self.deliver(id, event).is_handled() {
                self.redraw = true;
                return Some(id);
            }
            cur = self.node(id).and_then(|n| n.parent);
        }
        None
    }

    // ---- event dispatch ----------------------------------------------------------------

    /// Routes one event (see the module documentation) and returns whether the screen needs to be
    /// redrawn. Application events ([`Event::User`]) are ignored: they are for the application.
    pub fn dispatch<U>(&mut self, event: Event<U>) -> bool {
        self.ensure_links();
        self.validate_focus();
        match event {
            Event::Key(key) => self.dispatch_keyboard(&InputEvent::Key(key)),
            Event::Paste(text) => self.dispatch_keyboard(&InputEvent::Paste(text)),
            Event::Mouse(mouse) => self.dispatch_mouse(mouse),
            Event::Resize(w, h) => {
                self.screen = Rect::from_size(w, h);
                self.capture = None;
                self.redraw = true;
            }
            Event::User(_) => {}
        }
        self.validate_focus();
        self.notify_focus();
        self.deliver_messages();
        std::mem::take(&mut self.redraw)
    }

    fn deliver_messages(&mut self) {
        let Some(mut handler) = self.message_handler.take() else {
            return;
        };
        // A handler may emit further messages; bound the loop in case it never settles.
        for _ in 0..1000 {
            let batch = std::mem::take(&mut self.messages);
            if batch.is_empty() {
                break;
            }
            self.redraw = true;
            for message in batch {
                handler(message, self);
            }
        }
        if self.message_handler.is_none() {
            self.message_handler = Some(handler);
        }
    }

    fn dispatch_keyboard(&mut self, event: &InputEvent) {
        let modal = self.has_modal();

        // 1. First refusal for non-modal floats above the topmost modal float.
        let mut popups = Vec::new();
        for f in self.floats.iter().rev() {
            if f.options.modal {
                break;
            }
            popups.push(f.root);
        }
        let focus_layer = self.focused.map(|f| self.layer_root(f));
        for root in popups {
            if focus_layer == Some(root) {
                continue; // It has the focus: the normal chain below reaches it.
            }
            if self.deliver(root, event).is_handled() {
                self.redraw = true;
                return;
            }
        }

        // 2. The focused widget and its ancestors.
        if let Some(start) = self.focused.or_else(|| self.primary_root())
            && self.bubble(start, event).is_some()
        {
            return;
        }

        // 3. Application-wide fallback (never while a modal float is open).
        if !modal && let Some(mut fallback) = self.fallback.take() {
            let result = fallback(event, self);
            if self.fallback.is_none() {
                self.fallback = Some(fallback);
            }
            if result.is_handled() {
                self.redraw = true;
                return;
            }
        }

        // 4. Tab navigation.
        if self.tab_navigation
            && let InputEvent::Key(key) = event
        {
            if is_tab(*key) {
                self.focus_step(true);
            } else if is_back_tab(*key) {
                self.focus_step(false);
            }
        }
    }

    fn dispatch_mouse(&mut self, mouse: MouseEvent) {
        let event = InputEvent::Mouse(mouse);

        // A press that was handled captures the pointer until release.
        if let Some(captured) = self.capture.take()
            && self.effectively_visible(captured)
        {
            match mouse.kind {
                MouseKind::Drag(_) | MouseKind::Moved => {
                    self.capture = Some(captured);
                    if self.deliver(captured, &event).is_handled() {
                        self.redraw = true;
                    }
                    return;
                }
                MouseKind::Up(_) => {
                    if self.focus_on_click == FocusOnClick::Up {
                        self.focus_for_click(captured);
                    }
                    if self.deliver(captured, &event).is_handled() {
                        self.redraw = true;
                    }
                    return;
                }
                // A press or wheel step while captured means the release was lost.
                MouseKind::Down(_) | MouseKind::Wheel { .. } => {}
            }
        }

        let hit = self.hit_test(mouse.x, mouse.y);
        if self.has_modal() {
            let inside = hit.is_some_and(|h| self.allowed_layer(self.layer_root(h)));
            if !inside {
                // Swallowed: clicks outside a dialog do nothing, except that the root of the
                // topmost modal float may ask to hear about them (a menu closing itself).
                if let Some(root) = self.modal_index().map(|m| self.floats[m].root)
                    && self
                        .node(root)
                        .is_some_and(|n| n.widget.wants_outside_mouse())
                    && self.deliver(root, &event).is_handled()
                {
                    self.redraw = true;
                }
                return;
            }
        }
        let Some(target) = hit else { return };

        match (self.focus_on_click, mouse.kind) {
            (FocusOnClick::Down, MouseKind::Down(_)) | (FocusOnClick::Up, MouseKind::Up(_)) => {
                self.focus_for_click(target);
            }
            _ => {}
        }
        if let Some(handler) = self.bubble(target, &event)
            && matches!(mouse.kind, MouseKind::Down(_))
        {
            self.capture = Some(handler);
        }
    }

    /// Focuses the nearest focusable widget at or above `target`.
    fn focus_for_click(&mut self, target: WidgetId) {
        self.ensure_links();
        let mut cur = Some(target);
        for _ in 0..=MAX_DEPTH {
            let Some(id) = cur else { return };
            let Some(node) = self.node(id) else { return };
            if node.widget.is_focusable() {
                if self.focus_ok(id) && self.focused != Some(id) {
                    self.focused = Some(id);
                    self.redraw = true;
                }
                return;
            }
            cur = node.parent;
        }
    }

    /// The topmost widget whose rectangle from the previous render contains the cell, ignoring
    /// modal blocking (see the module documentation for how routing applies it).
    pub fn hit_test(&self, x: u16, y: u16) -> Option<WidgetId> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y) && self.effectively_visible(h.id))
            .map(|h| h.id)
    }

    // ---- rendering ---------------------------------------------------------------------

    /// Draws the base layout and the floats into `buf` (which should be blank and as large as
    /// the screen), records the hit rectangles for the mouse, and returns where the text cursor
    /// should be shown: the focused widget's [`Widget::cursor_position`].
    pub fn render(&mut self, buf: &mut Buffer) -> Option<(u16, u16)> {
        self.screen = buf.area();
        self.ensure_links();
        self.validate_focus();
        self.notify_focus();
        self.hits.clear();
        for slot in &mut self.slots {
            if let Some(node) = slot.node.as_mut() {
                node.rect = Rect::default();
            }
        }
        self.focus_chain.clear();
        let mut cur = self.focused;
        for _ in 0..=MAX_DEPTH {
            let Some(id) = cur else { break };
            self.focus_chain.push(id);
            cur = self.node(id).and_then(|n| n.parent);
        }

        if let Some(root) = self.root {
            self.render_node(root, self.screen, buf, 0, "");
        }
        for i in 0..self.floats.len() {
            let root = self.floats[i].root;
            let rect = self.place_float(i);
            self.floats[i].rect = rect;
            if rect.is_empty() || !self.node(root).is_some_and(|n| n.widget.is_visible()) {
                continue;
            }
            buf.fill(rect, Style::new());
            self.render_node(root, rect, buf, 0, "");
        }

        let focused = self.focused?;
        let node = self.node(focused)?;
        if node.rect.is_empty() {
            return None;
        }
        let (x, y) = node.widget.cursor_position(node.rect)?;
        node.rect.contains(x, y).then_some((x, y))
    }

    fn render_node(
        &mut self,
        id: WidgetId,
        area: Rect,
        buf: &mut Buffer,
        depth: usize,
        context: &str,
    ) {
        if depth > MAX_DEPTH || area.is_empty() {
            return;
        }
        let index = id.index as usize;
        let focused = self.focused == Some(id);
        let focus_within = self.focus_chain.contains(&id);
        let Some(slot) = self.slots.get_mut(index) else {
            return;
        };
        let Some(node) = slot
            .node
            .as_mut()
            .filter(|_| slot.generation == id.generation)
        else {
            return;
        };
        if !node.widget.is_visible() {
            return;
        }
        node.rect = area;
        self.hits.push(HitEntry { id, rect: area });
        let mut ctx = RenderCtx {
            id,
            focused,
            focus_within,
            screen: self.screen,
            stylesheet: &self.stylesheet,
            hits: &mut self.hits,
            context,
        };
        node.widget.render(area, buf, &mut ctx);
        // What the descendants inherit: this widget's context class names, after ours.
        let child_context = match node.widget.style_context() {
            Some(names) if !names.trim().is_empty() => {
                let mut c = context.to_owned();
                for name in names.split_whitespace() {
                    if !c.is_empty() {
                        c.push(' ');
                    }
                    c.push_str("class:");
                    c.push_str(name);
                }
                c
            }
            _ => context.to_owned(),
        };

        let mut children = Vec::new();
        if let Some(node) = node_in(&self.slots, id)
            && !node.widget.children().is_empty()
        {
            node.widget
                .layout(area, &View { slots: &self.slots }, &mut children);
        }
        for (child, rect) in children {
            // Whatever a container computed, a child never draws outside its parent.
            self.render_node(
                child,
                rect.intersection(area),
                buf,
                depth + 1,
                &child_context,
            );
        }
    }

    /// Computes where float `i` goes this frame.
    fn place_float(&mut self, i: usize) -> Rect {
        let screen = self.screen;
        let (root, options) = (self.floats[i].root, self.floats[i].options);
        let Some(node) = self.node(root) else {
            return Rect::default();
        };
        if !node.widget.is_visible() {
            return Rect::default();
        }
        let view = View { slots: &self.slots };
        let hd = view.dimension(root, Axis::Horizontal, screen.height);
        let width = hd.clamp_preferred(screen.width);
        let vd = view.dimension(root, Axis::Vertical, width);
        let height = vd.clamp_preferred(screen.height);

        match options.placement {
            Placement::Center => center_in(screen, width, height),
            Placement::Anchored { x, y } => anchor_popup((x, y), (width, height), screen),
            Placement::Cursor => {
                let inside = self.focused.is_some_and(|f| self.in_subtree(f, root));
                let live = if inside { None } else { self.focused_menu() };
                if live.is_some() {
                    self.floats[i].anchor = live;
                }
                let anchor = live
                    .or(self.floats[i].anchor)
                    .unwrap_or((screen.x, screen.y));
                anchor_popup(anchor, (width, height), screen)
            }
            Placement::Fixed(rect) => rect.intersection(screen),
        }
    }

    /// The menu-anchor cell of the focused widget ([`Widget::menu_position`], by default its text
    /// cursor), from its latest drawn rectangle.
    fn focused_menu(&self) -> Option<(u16, u16)> {
        let node = self.node(self.focused?)?;
        if node.rect.is_empty() {
            return None;
        }
        node.widget.menu_position(node.rect)
    }
}

fn is_tab(key: Key) -> bool {
    key.code == KeyCode::Tab && key.mods.is_empty()
}

fn is_back_tab(key: Key) -> bool {
    (key.code == KeyCode::BackTab && key.mods.is_empty())
        || (key.code == KeyCode::Tab && key.mods == Modifiers::SHIFT)
}

impl<M: 'static> App for Ui<M> {
    type User = ();

    fn handle_event(&mut self, event: Event<()>) -> bool {
        let redraw = self.dispatch(event);
        if self.message_handler.is_none() {
            // Nobody consumes the messages in this configuration: do not let them pile up.
            self.messages.clear();
        }
        redraw
    }

    fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)> {
        Ui::render(self, buffer)
    }

    fn should_quit(&self) -> bool {
        self.quit
    }
}

#[cfg(test)]
mod hook_tests;
#[cfg(test)]
mod tests;
