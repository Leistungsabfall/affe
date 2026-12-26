//! The [`Widget`] trait, the contexts widgets receive, and the container widgets.
//!
//! # The model
//!
//! Widgets are **retained**: they are created once, stored in a [`Ui`](crate::ui::Ui) (an arena
//! addressed by [`WidgetId`]) and live until removed. Their state, focus and event routing belong
//! to the `Ui`, but they are **drawn immediately**: [`Widget::render`] paints into the frame
//! [`Buffer`] whenever the UI is invalidated, and nothing is kept per frame except the list of
//! rectangles used for mouse hit-testing.
//!
//! There are no `Rc<RefCell<_>>` links between widgets. A container stores the [`WidgetId`]s of its
//! children (see [`Widget::children`]); a widget that wants something to happen elsewhere does not
//! reach for it, it asks through its context:
//!
//! - [`EventCtx`] (in [`Widget::handle_event`]): move focus, open or close floats, show or hide a
//!   [`Conditional`], post an application message `M`, request a redraw or quit. Requests are
//!   collected and applied by the `Ui` right after the handler returns, in order.
//! - [`RenderCtx`] (in [`Widget::render`]): whether the widget is focused, the stylesheet, and the
//!   registration of extra mouse-hit rectangles.
//!
//! # Containers
//!
//! A container is an ordinary widget that reports its children and how it places them:
//! [`Widget::children`], [`Widget::layout`] and [`Widget::dimension`]. [`HSplit`] stacks children
//! top to bottom, [`VSplit`] places them side by side (the prompt_toolkit naming: an `HSplit` is
//! divided by *horizontal* lines). A child is sized by a [`Dimension`] given when it is added, or,
//! when added with `auto`, by its own [`Widget::dimension`]. [`Conditional`] shows its child only
//! while a flag (or predicate) holds: a hidden widget takes no space, is skipped by the Tab order,
//! and receives no events and no mouse clicks.
//!
//! Containers do not forward events: the `Ui` routes keyboard events to the focused widget and lets
//! them bubble to its ancestors, and mouse events to the widget under the pointer (see the
//! [`ui`](crate::ui) module).

use std::any::Any;

use crate::buffer::{Buffer, Rect};
use crate::key::Key;
use crate::layout::{Axis, Dimension, distribute, split_rect};
use crate::mouse::MouseEvent;
use crate::style::{Style, Stylesheet};

/// The address of a widget in a [`Ui`](crate::ui::Ui).
///
/// An id carries a generation, so an id of a removed widget never silently addresses a different
/// widget that reused its slot: operations on stale ids fail (return `false`/`None`) instead.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct WidgetId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

impl std::fmt::Debug for WidgetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WidgetId({}v{})", self.index, self.generation)
    }
}

/// An input event as widgets see it: the [`Event`](crate::event::Event) variants that are
/// addressed to a widget (resize and user events are handled by the `Ui` and the application).
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    /// A normalized key press.
    Key(Key),
    /// A mouse event; coordinates are absolute screen cells (use [`EventCtx::area`] to make them
    /// relative to the widget).
    Mouse(MouseEvent),
    /// Bracketed paste.
    Paste(String),
}

/// What a widget did with an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventResult {
    /// Not consumed: the event bubbles to the widget's parent (and eventually to the `Ui`'s
    /// fallbacks, such as Tab navigation). Does not by itself cause a redraw.
    Ignored,
    /// Consumed. The screen is redrawn.
    Handled,
}

impl EventResult {
    /// Whether the event was consumed.
    pub const fn is_handled(self) -> bool {
        matches!(self, EventResult::Handled)
    }
}

/// Where a float is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Centred on the screen (dialogs).
    Center,
    /// Next to the cell `(x, y)`: below it, flipped above near the bottom edge, shifted left near
    /// the right edge (see [`anchor_popup`](crate::layout::anchor_popup)).
    Anchored {
        /// Column of the anchor cell.
        x: u16,
        /// Row of the anchor cell.
        y: u16,
    },
    /// Like [`Placement::Anchored`], following the menu position of the focused widget
    /// ([`Widget::menu_position`], by default its text cursor), recomputed every frame
    /// (completion popups).
    Cursor,
    /// Exactly this rectangle (clipped to the screen).
    Fixed(Rect),
}

/// How opening a float moves the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatFocus {
    /// Leave the focus where it is. (Not meaningful for modal floats, which always take focus: it
    /// behaves like [`FloatFocus::First`] for them.)
    Keep,
    /// Focus the first focusable widget in the float.
    First,
    /// Focus this widget, which must be a focusable widget inside the float (otherwise
    /// [`FloatFocus::First`] applies).
    Widget(WidgetId),
}

/// Options for opening a float, see [`Ui::open_float`](crate::ui::Ui::open_float).
///
/// - A **modal** float (a dialog) captures the keyboard: Tab cycles only inside it, keys never
///   reach the base layer or the global fallback, and mouse events outside it are swallowed.
///   Closing it restores the focus the widget had when the float was opened.
/// - A **non-modal** float (a popup) leaves the base layer interactive. It gets the first refusal
///   on keyboard events (its root widget's [`Widget::handle_event`]); whatever it returns
///   [`EventResult::Ignored`] for falls through to the focused widget.
///
/// Floats are drawn in ascending `z` order (later-opened floats are above earlier ones with the
/// same `z`); the topmost modal float defines the focus scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatOptions {
    /// Whether the float captures the keyboard and blocks the layers below.
    pub modal: bool,
    /// Where the float goes. Its size comes from the root widget's [`Widget::dimension`]
    /// (preferred size, limited to the screen).
    pub placement: Placement,
    /// Stacking order; higher is drawn later (above).
    pub z: i16,
    /// How focus moves when the float opens.
    pub focus: FloatFocus,
    /// Whether closing the float also removes its widgets from the `Ui`.
    pub dispose_on_close: bool,
}

impl FloatOptions {
    /// A modal dialog centred on the screen that takes focus.
    pub const fn dialog() -> FloatOptions {
        FloatOptions {
            modal: true,
            placement: Placement::Center,
            z: 0,
            focus: FloatFocus::First,
            dispose_on_close: false,
        }
    }

    /// A non-modal popup at `placement` that keeps the focus where it is.
    pub const fn popup(placement: Placement) -> FloatOptions {
        FloatOptions {
            modal: false,
            placement,
            z: 0,
            focus: FloatFocus::Keep,
            dispose_on_close: false,
        }
    }

    /// Sets the stacking order.
    pub const fn with_z(mut self, z: i16) -> FloatOptions {
        self.z = z;
        self
    }

    /// Sets how focus moves when the float opens.
    pub const fn with_focus(mut self, focus: FloatFocus) -> FloatOptions {
        self.focus = focus;
        self
    }

    /// Sets the placement.
    pub const fn with_placement(mut self, placement: Placement) -> FloatOptions {
        self.placement = placement;
        self
    }

    /// Makes closing the float remove its widgets from the `Ui`.
    pub const fn disposing(mut self) -> FloatOptions {
        self.dispose_on_close = true;
        self
    }
}

/// A request made by a widget through its [`EventCtx`], applied by the `Ui` after the handler
/// returns.
pub(crate) enum Request<M> {
    FocusNext,
    FocusPrev,
    Focus(WidgetId),
    OpenFloat(WidgetId, FloatOptions),
    CloseFloat(WidgetId),
    CloseEnclosingFloat(WidgetId),
    SetVisible(WidgetId, bool),
    Emit(M),
    Invalidate,
    Quit,
}

/// The context of [`Widget::handle_event`].
pub struct EventCtx<'a, M> {
    pub(crate) id: WidgetId,
    pub(crate) area: Rect,
    pub(crate) focused: bool,
    pub(crate) focus: Option<WidgetId>,
    pub(crate) requests: &'a mut Vec<Request<M>>,
}

impl<M> EventCtx<'_, M> {
    /// The id of the widget handling the event.
    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// The rectangle the widget occupied in the previous render (empty before the first render).
    pub fn area(&self) -> Rect {
        self.area
    }

    /// Whether the widget has the keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// The widget that has the keyboard focus right now (not necessarily this widget: a container
    /// that received a bubbled key can ask where the focus is).
    pub fn focused_widget(&self) -> Option<WidgetId> {
        self.focus
    }

    /// Moves the focus to the next widget in Tab order (wrapping around).
    pub fn focus_next(&mut self) {
        self.requests.push(Request::FocusNext);
    }

    /// Moves the focus to the previous widget in Tab order (wrapping around).
    pub fn focus_prev(&mut self) {
        self.requests.push(Request::FocusPrev);
    }

    /// Focuses `id` if it is a visible, focusable widget in the active focus scope.
    pub fn focus(&mut self, id: WidgetId) {
        self.requests.push(Request::Focus(id));
    }

    /// Opens `root` (a widget not part of the base layout) as a float.
    pub fn open_float(&mut self, root: WidgetId, options: FloatOptions) {
        self.requests.push(Request::OpenFloat(root, options));
    }

    /// Closes the float whose root is `root`, restoring the previous focus.
    pub fn close_float(&mut self, root: WidgetId) {
        self.requests.push(Request::CloseFloat(root));
    }

    /// Closes the float this widget is part of (the usual way for a dialog to close itself on
    /// Esc). Does nothing if the widget is not inside a float.
    pub fn close_enclosing_float(&mut self) {
        self.requests.push(Request::CloseEnclosingFloat(self.id));
    }

    /// Shows or hides a [`Conditional`] widget.
    pub fn set_visible(&mut self, conditional: WidgetId, visible: bool) {
        self.requests
            .push(Request::SetVisible(conditional, visible));
    }

    /// Posts an application message, retrievable with
    /// [`Ui::take_messages`](crate::ui::Ui::take_messages) or delivered to the message hook.
    pub fn emit(&mut self, message: M) {
        self.requests.push(Request::Emit(message));
    }

    /// Requests a redraw even though the event was not consumed.
    pub fn invalidate(&mut self) {
        self.requests.push(Request::Invalidate);
    }

    /// Asks the application to quit (the event loop returns).
    pub fn quit(&mut self) {
        self.requests.push(Request::Quit);
    }
}

/// A rectangle registered for hit-testing, owned by a widget.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HitEntry {
    pub(crate) id: WidgetId,
    pub(crate) rect: Rect,
}

/// The context of [`Widget::render`].
pub struct RenderCtx<'a> {
    pub(crate) id: WidgetId,
    pub(crate) focused: bool,
    pub(crate) focus_within: bool,
    pub(crate) screen: Rect,
    pub(crate) stylesheet: &'a Stylesheet,
    pub(crate) hits: &'a mut Vec<HitEntry>,
    /// `class:` references contributed by the ancestors' [`Widget::style_context`], outermost
    /// first (empty at the top of a layer).
    pub(crate) context: &'a str,
}

impl RenderCtx<'_> {
    /// The id of the widget being drawn.
    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Whether this widget has the keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// Whether this widget or one of its descendants has the keyboard focus (for containers that
    /// highlight themselves, like a frame around the focused field).
    pub fn has_focus_within(&self) -> bool {
        self.focus_within
    }

    /// The whole screen, for widgets that adapt to the terminal size.
    pub fn screen(&self) -> Rect {
        self.screen
    }

    /// The stylesheet.
    pub fn stylesheet(&self) -> &Stylesheet {
        self.stylesheet
    }

    /// Resolves a style string such as `"class:dialog.body bold"` against the stylesheet.
    ///
    /// The classes named by the ancestors' [`Widget::style_context`] are active first, so a rule
    /// keyed by several classes (`"dialog.body text-area"`) applies to a `text-area` widget
    /// inside a `dialog.body` container, like a descendant selector.
    pub fn style(&self, style_str: &str) -> Style {
        if self.context.is_empty() {
            self.stylesheet.resolve(style_str)
        } else {
            self.stylesheet
                .resolve(&format!("{} {style_str}", self.context))
        }
    }

    /// Makes `rect` (clipped by nothing: it should lie inside the screen) answer mouse events for
    /// this widget in addition to its own area, drawn above the widgets rendered before it. Use it
    /// for decorations outside the widget's area, like the shadow of a dialog, that must still
    /// block clicks.
    pub fn add_hit_rect(&mut self, rect: Rect) {
        if !rect.is_empty() {
            self.hits.push(HitEntry { id: self.id, rect });
        }
    }
}

/// What a container may ask about its children while laying them out.
pub trait LayoutQuery {
    /// Whether `id` exists and is visible ([`Widget::is_visible`]).
    fn is_visible(&self, id: WidgetId) -> bool;

    /// The size hint of child `id` along `axis`, given the room `cross` available across.
    /// A missing or hidden child has [`Dimension::zero`].
    fn dimension(&self, id: WidgetId, axis: Axis, cross: u16) -> Dimension;
}

/// A piece of user interface. See the [module documentation](self) for the model.
///
/// Only [`Widget::render`] is required. `M` is the application message type widgets can
/// [`emit`](EventCtx::emit) (use `()` if there is none).
pub trait Widget<M = ()>: Any {
    /// Draws the widget into `area` of `buf`. Draw only inside `area` (it is not clipped for you).
    /// Containers draw only their own decoration here; their children are rendered by the `Ui`
    /// afterwards, on top.
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>);

    /// Handles an input event: a key press or paste while the widget (or a descendant that
    /// ignored it) has focus, or a mouse event over it. Return [`EventResult::Ignored`] to let the
    /// event bubble to the parent.
    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let _ = (event, ctx);
        EventResult::Ignored
    }

    /// Whether the widget can take the keyboard focus (and appears in the Tab order).
    fn is_focusable(&self) -> bool {
        false
    }

    /// Called by the `Ui` whenever the keyboard focus moves onto (`focused == true`) or off
    /// (`false`) this widget, however it happened: Tab, a click, [`Ui::focus`](crate::ui::Ui::focus), a float opening or
    /// closing, a widget being hidden. It runs once per move, after the event that caused it has
    /// been handled and before the next frame is drawn; requests made through `ctx` are applied
    /// like those of [`Widget::handle_event`]. Typical uses: select all the text of a field that
    /// just got the focus, or close a popup when it loses it. The default does nothing.
    fn on_focus_changed(&mut self, focused: bool, ctx: &mut EventCtx<'_, M>) {
        let _ = (focused, ctx);
    }

    /// Class names (space separated, without `class:`) that apply to every descendant when it
    /// resolves styles through [`RenderCtx::style`], in addition to those of its own ancestors.
    /// A dialog returns `"dialog.body"` so that the `dialog.body text-area` rule colours the input
    /// field inside it. The widget's own rendering does not see its own context.
    fn style_context(&self) -> Option<&str> {
        None
    }

    /// Whether, while this widget is the root of the topmost *modal* float, mouse events outside
    /// the float are delivered to it (instead of being silently swallowed). The events carry
    /// absolute coordinates and nobody else sees them. Used by a menu that closes when you click
    /// elsewhere. The default is `false`.
    fn wants_outside_mouse(&self) -> bool {
        false
    }

    /// Whether the widget is shown. A hidden widget (and its subtree) takes no space in splits, is
    /// not drawn, cannot be focused, and receives no events.
    fn is_visible(&self) -> bool {
        true
    }

    /// Where the terminal cursor goes while this widget has focus, in absolute screen
    /// coordinates, given the `area` it was last drawn in. `None` hides the cursor.
    fn cursor_position(&self, area: Rect) -> Option<(u16, u16)> {
        let _ = area;
        None
    }

    /// Where a [`Placement::Cursor`] float (a completion menu) is anchored while this widget has
    /// focus, in absolute screen coordinates, given the `area` it was last drawn in (prompt_toolkit's
    /// `menu_position`). The default is the text cursor ([`Widget::cursor_position`]).
    fn menu_position(&self, area: Rect) -> Option<(u16, u16)> {
        self.cursor_position(area)
    }

    /// The size the widget would like along `axis` when `cross` cells are available across the
    /// other axis. Used for children added with `auto` and to size floats. The default is
    /// [`Dimension::fill`].
    fn dimension(&self, axis: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
        let _ = (axis, cross, query);
        Dimension::fill()
    }

    /// The child widgets, in document order.
    fn children(&self) -> &[WidgetId] {
        &[]
    }

    /// The children in Tab order. The default is document order; a container with an explicit
    /// order returns it here.
    fn focus_children(&self) -> Vec<WidgetId> {
        self.children().to_vec()
    }

    /// Computes the rectangle of each visible child inside `area`, appending `(child, rect)` to
    /// `out`. The default gives every visible child the whole `area` (right for a wrapper with one
    /// child). A child omitted from `out` is not rendered this frame.
    fn layout(&self, area: Rect, query: &dyn LayoutQuery, out: &mut Vec<(WidgetId, Rect)>) {
        for &child in self.children() {
            if query.is_visible(child) {
                out.push((child, area));
            }
        }
    }
}

impl<M: 'static> dyn Widget<M> {
    /// Downcasts to the concrete widget type.
    pub fn downcast_ref<T: Widget<M>>(&self) -> Option<&T> {
        let any: &dyn Any = self;
        any.downcast_ref()
    }

    /// Downcasts to the concrete widget type, mutably.
    pub fn downcast_mut<T: Widget<M>>(&mut self) -> Option<&mut T> {
        let any: &mut dyn Any = self;
        any.downcast_mut()
    }
}

/// The children of a split with their sizes and optional explicit focus order.
#[derive(Debug, Default)]
struct SplitCore {
    ids: Vec<WidgetId>,
    dims: Vec<Option<Dimension>>,
    order: Vec<WidgetId>,
}

impl SplitCore {
    fn push(&mut self, id: WidgetId, dim: Option<Dimension>) {
        self.ids.push(id);
        self.dims.push(dim);
    }

    fn remove(&mut self, id: WidgetId) {
        if let Some(i) = self.ids.iter().position(|&c| c == id) {
            self.ids.remove(i);
            self.dims.remove(i);
        }
        self.order.retain(|&c| c != id);
    }

    /// The size hint of visible child `i` along `axis`.
    fn child_dimension(
        &self,
        i: usize,
        axis: Axis,
        cross: u16,
        query: &dyn LayoutQuery,
    ) -> Dimension {
        self.dims[i].unwrap_or_else(|| query.dimension(self.ids[i], axis, cross))
    }

    fn layout(
        &self,
        main: Axis,
        area: Rect,
        query: &dyn LayoutQuery,
        out: &mut Vec<(WidgetId, Rect)>,
    ) {
        let visible: Vec<usize> = (0..self.ids.len())
            .filter(|&i| query.is_visible(self.ids[i]))
            .collect();
        let cross = area.extent(main.cross());
        let dims: Vec<Dimension> = visible
            .iter()
            .map(|&i| self.child_dimension(i, main, cross, query))
            .collect();
        let sizes = distribute(area.extent(main), &dims);
        let rects = split_rect(area, main, &sizes);
        out.extend(visible.iter().map(|&i| self.ids[i]).zip(rects));
    }

    fn dimension(&self, main: Axis, ask: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
        // An explicit size hint describes the child's share of the *main* axis; across it the
        // child's own preference counts (a `fill()` column must not make its row infinitely tall).
        let dims = (0..self.ids.len())
            .filter(|&i| query.is_visible(self.ids[i]))
            .map(|i| {
                if ask == main {
                    self.child_dimension(i, ask, cross, query)
                } else {
                    query.dimension(self.ids[i], ask, cross)
                }
            });
        if ask == main {
            Dimension::sum(dims)
        } else {
            Dimension::largest(dims)
        }
    }

    fn focus_children(&self) -> Vec<WidgetId> {
        let mut out: Vec<WidgetId> = self
            .order
            .iter()
            .copied()
            .filter(|id| self.ids.contains(id))
            .collect();
        for &id in &self.ids {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }
}

macro_rules! split_widget {
    ($(#[$doc:meta])* $name:ident, $main:expr) => {
        $(#[$doc])*
        #[derive(Debug, Default)]
        pub struct $name {
            core: SplitCore,
        }

        impl $name {
            /// An empty split.
            pub fn new() -> $name {
                $name::default()
            }

            /// Adds a child with an explicit size hint.
            #[must_use]
            pub fn child(mut self, id: WidgetId, size: Dimension) -> $name {
                self.core.push(id, Some(size));
                self
            }

            /// Adds a child sized by its own [`Widget::dimension`].
            #[must_use]
            pub fn auto(mut self, id: WidgetId) -> $name {
                self.core.push(id, None);
                self
            }

            /// Sets an explicit Tab order: the listed children come first, in this order; the
            /// remaining children follow in document order. (Each child's own subtree is
            /// traversed at the child's position.)
            #[must_use]
            pub fn focus_order(mut self, order: impl IntoIterator<Item = WidgetId>) -> $name {
                self.core.order = order.into_iter().collect();
                self
            }

            /// Appends a child with an explicit size hint (for a split already in a `Ui`, via
            /// [`Ui::get_mut`](crate::ui::Ui::get_mut)).
            pub fn push(&mut self, id: WidgetId, size: Dimension) {
                self.core.push(id, Some(size));
            }

            /// Appends an auto-sized child.
            pub fn push_auto(&mut self, id: WidgetId) {
                self.core.push(id, None);
            }

            /// Removes a child (the widget itself stays in the `Ui`).
            pub fn remove(&mut self, id: WidgetId) {
                self.core.remove(id);
            }

            /// The number of children, visible or not.
            pub fn len(&self) -> usize {
                self.core.ids.len()
            }

            /// Whether the split has no children.
            pub fn is_empty(&self) -> bool {
                self.core.ids.is_empty()
            }
        }

        impl<M> Widget<M> for $name {
            fn render(&mut self, _area: Rect, _buf: &mut Buffer, _ctx: &mut RenderCtx<'_>) {}

            fn dimension(&self, axis: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
                self.core.dimension($main, axis, cross, query)
            }

            fn children(&self) -> &[WidgetId] {
                &self.core.ids
            }

            fn focus_children(&self) -> Vec<WidgetId> {
                self.core.focus_children()
            }

            fn layout(&self, area: Rect, query: &dyn LayoutQuery, out: &mut Vec<(WidgetId, Rect)>) {
                self.core.layout($main, area, query, out);
            }
        }
    };
}

split_widget!(
    /// Stacks its children top to bottom (heights are divided; every child spans the full width).
    HSplit,
    Axis::Vertical
);

split_widget!(
    /// Places its children side by side (widths are divided; every child spans the full height).
    VSplit,
    Axis::Horizontal
);

/// A wrapper that shows its child only while a condition holds.
///
/// Hidden, the child (and its subtree) takes no space in a split, is not drawn, is skipped by Tab
/// navigation (if it had the focus, the focus moves on), and receives neither keys nor mouse
/// events. The condition is a flag set with [`Conditional::set_visible`] (or, from an event
/// handler, [`EventCtx::set_visible`]; or [`Ui::set_visible`](crate::ui::Ui::set_visible)), or a
/// predicate given to [`Conditional::when`].
pub struct Conditional {
    child: [WidgetId; 1],
    visible: bool,
    predicate: Option<Box<dyn Fn() -> bool>>,
}

impl Conditional {
    /// Wraps `child`, initially shown or hidden according to `visible`.
    pub fn new(child: WidgetId, visible: bool) -> Conditional {
        Conditional {
            child: [child],
            visible,
            predicate: None,
        }
    }

    /// Wraps `child`, shown whenever `predicate()` is true (evaluated on every query; keep it
    /// cheap, for example a read of an `Rc<Cell<bool>>` or an atomic).
    pub fn when(child: WidgetId, predicate: impl Fn() -> bool + 'static) -> Conditional {
        Conditional {
            child: [child],
            visible: true,
            predicate: Some(Box::new(predicate)),
        }
    }

    /// Sets the flag (ignored when the condition is a predicate).
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// The wrapped child.
    pub fn child(&self) -> WidgetId {
        self.child[0]
    }
}

impl<M> Widget<M> for Conditional {
    fn render(&mut self, _area: Rect, _buf: &mut Buffer, _ctx: &mut RenderCtx<'_>) {}

    fn is_visible(&self) -> bool {
        self.predicate.as_ref().map_or(self.visible, |p| p())
    }

    fn dimension(&self, axis: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
        query.dimension(self.child[0], axis, cross)
    }

    fn children(&self) -> &[WidgetId] {
        &self.child
    }
}
