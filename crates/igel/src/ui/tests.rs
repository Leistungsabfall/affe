//! Tests for the widget tree: layout sizing, focus, modal floats, hit-testing and the event loop
//! integration. They render through [`TestBackend`] so they check what a terminal would show.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::time::Instant;

use crossterm::event as ct;
use proptest::prelude::*;

use super::*;
use crate::event::{EventLoop, EventSource};
use crate::key::KeyCode;
use crate::mouse::{MouseButton, WheelDirection};
use crate::terminal::Backend;
use crate::testing::TestBackend;
use crate::widget::{HSplit, VSplit};

type Log = Rc<RefCell<Vec<String>>>;
type Handler = Box<dyn FnMut(&InputEvent, &mut EventCtx<'_, String>) -> EventResult>;

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

/// A configurable test widget: fills its area with a character (upper case while focused), logs
/// the events it receives, and can act as a one-level container.
struct Probe {
    name: &'static str,
    fill: char,
    focusable: bool,
    w: Dimension,
    h: Dimension,
    cursor: Option<(u16, u16)>,
    extra_hit: Option<Rect>,
    kids: Vec<WidgetId>,
    log: Log,
    handler: Handler,
}

fn probe(log: &Log, name: &'static str, fill: char) -> Probe {
    Probe {
        name,
        fill,
        focusable: false,
        w: Dimension::fill(),
        h: Dimension::fill(),
        cursor: None,
        extra_hit: None,
        kids: Vec::new(),
        log: log.clone(),
        handler: Box::new(|_, _| EventResult::Ignored),
    }
}

impl Probe {
    fn focusable(mut self) -> Probe {
        self.focusable = true;
        self
    }

    fn size(mut self, w: Dimension, h: Dimension) -> Probe {
        self.w = w;
        self.h = h;
        self
    }

    fn cursor(mut self, x: u16, y: u16) -> Probe {
        self.cursor = Some((x, y));
        self
    }

    fn kids(mut self, kids: Vec<WidgetId>) -> Probe {
        self.kids = kids;
        self
    }

    fn on(
        mut self,
        f: impl FnMut(&InputEvent, &mut EventCtx<'_, String>) -> EventResult + 'static,
    ) -> Probe {
        self.handler = Box::new(f);
        self
    }
}

fn describe(event: &InputEvent) -> String {
    match event {
        InputEvent::Key(k) => format!("{:?}", k.code),
        InputEvent::Mouse(m) => format!("{:?}@{},{}", m.kind, m.x, m.y),
        InputEvent::Paste(s) => format!("paste {s}"),
    }
}

impl Widget<String> for Probe {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let ch = if ctx.is_focused() {
            self.fill.to_ascii_uppercase()
        } else {
            self.fill
        };
        let row: String = std::iter::repeat_n(ch, usize::from(area.width)).collect();
        for y in area.y..area.y + area.height {
            buf.set_string(area.x, y, &row, Style::new());
        }
        if let Some(rect) = self.extra_hit {
            ctx.add_hit_rect(rect);
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, String>) -> EventResult {
        self.log
            .borrow_mut()
            .push(format!("{} {}", self.name, describe(event)));
        (self.handler)(event, ctx)
    }

    fn is_focusable(&self) -> bool {
        self.focusable
    }

    fn cursor_position(&self, area: Rect) -> Option<(u16, u16)> {
        self.cursor.map(|(x, y)| (area.x + x, area.y + y))
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => self.w,
            Axis::Vertical => self.h,
        }
    }

    fn children(&self) -> &[WidgetId] {
        &self.kids
    }
}

fn draw(ui: &mut Ui<String>, tb: &mut TestBackend) {
    let (w, h) = tb.size().unwrap();
    let mut buf = Buffer::new(w, h);
    let cursor = ui.render(&mut buf);
    tb.draw(&buf, cursor).unwrap();
}

fn key(c: char) -> Event<()> {
    Event::Key(Key::char(c))
}

fn plain(code: KeyCode) -> Event<()> {
    Event::Key(Key::plain(code))
}

fn mouse(kind: MouseKind, x: u16, y: u16) -> Event<()> {
    Event::Mouse(MouseEvent {
        kind,
        x,
        y,
        mods: Modifiers::NONE,
        time: Instant::now(),
    })
}

fn down(x: u16, y: u16) -> Event<()> {
    mouse(MouseKind::Down(MouseButton::Left), x, y)
}

fn up(x: u16, y: u16) -> Event<()> {
    mouse(MouseKind::Up(MouseButton::Left), x, y)
}

fn drag(x: u16, y: u16) -> Event<()> {
    mouse(MouseKind::Drag(MouseButton::Left), x, y)
}

fn click(ui: &mut Ui<String>, x: u16, y: u16) {
    ui.dispatch(down(x, y));
    ui.dispatch(up(x, y));
}

/// A 40×10 screen: two focusable panes side by side above a one-row status line, plus a
/// dialog (two focusable buttons) that is not open yet.
struct Fix {
    ui: Ui<String>,
    tb: TestBackend,
    log: Log,
    a: WidgetId,
    b: WidgetId,
    status: WidgetId,
    dialog: WidgetId,
    ok: WidgetId,
    cancel: WidgetId,
}

fn fix() -> Fix {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a').focusable());
    let b = ui.add(probe(&log, "b", 'b').focusable());
    let status = ui.add(probe(&log, "s", 's'));
    let panes = ui.add(
        VSplit::new()
            .child(a, Dimension::fill())
            .child(b, Dimension::fill()),
    );
    let root = ui.add(
        HSplit::new()
            .child(panes, Dimension::fill())
            .child(status, Dimension::fixed(1)),
    );
    ui.set_root(root);
    let ok = ui.add(
        probe(&log, "ok", 'o')
            .focusable()
            .size(Dimension::fixed(5), Dimension::fixed(1)),
    );
    let cancel = ui.add(
        probe(&log, "cancel", 'c')
            .focusable()
            .size(Dimension::fixed(6), Dimension::fixed(1)),
    );
    let dialog = ui.add(VSplit::new().auto(ok).auto(cancel));
    let mut tb = TestBackend::new(40, 10);
    draw(&mut ui, &mut tb);
    Fix {
        ui,
        tb,
        log,
        a,
        b,
        status,
        dialog,
        ok,
        cancel,
    }
}

impl Fix {
    fn redraw(&mut self) {
        draw(&mut self.ui, &mut self.tb);
    }

    fn open_dialog(&mut self) {
        assert!(self.ui.open_float(self.dialog, FloatOptions::dialog()));
        self.redraw();
    }
}

// ---- layout ---------------------------------------------------------------------------------

#[test]
fn hsplit_stacks_fixed_and_fill_children() {
    let f = fix();
    assert_eq!(f.ui.rect(f.a), Rect::new(0, 0, 20, 9));
    assert_eq!(f.ui.rect(f.b), Rect::new(20, 0, 20, 9));
    assert_eq!(f.ui.rect(f.status), Rect::new(0, 9, 40, 1));
    let lines = f.tb.lines();
    assert_eq!(lines[0], format!("{}{}", "A".repeat(20), "b".repeat(20)));
    assert_eq!(lines[9], "s".repeat(40));
}

#[test]
fn vsplit_divides_width_by_weight() {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a'));
    let b = ui.add(probe(&log, "b", 'b'));
    let root = ui.add(
        VSplit::new()
            .child(a, Dimension::weighted(1))
            .child(b, Dimension::weighted(2)),
    );
    ui.set_root(root);
    let mut tb = TestBackend::new(12, 2);
    draw(&mut ui, &mut tb);
    assert_eq!(ui.rect(a), Rect::new(0, 0, 4, 2));
    assert_eq!(ui.rect(b), Rect::new(4, 0, 8, 2));
    assert_eq!(tb.line(1), "aaaabbbbbbbb");
}

#[test]
fn min_max_children_are_clamped_and_leftover_flows_on() {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a'));
    let b = ui.add(probe(&log, "b", 'b'));
    let root = ui.add(
        HSplit::new()
            .child(a, Dimension::range(2, 4))
            .child(b, Dimension::fill()),
    );
    ui.set_root(root);
    let mut tb = TestBackend::new(5, 10);
    draw(&mut ui, &mut tb);
    assert_eq!(ui.rect(a).height, 4);
    assert_eq!(ui.rect(b).height, 6);
}

#[test]
fn nested_splits_divide_recursively() {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a'));
    let b = ui.add(probe(&log, "b", 'b'));
    let c = ui.add(probe(&log, "c", 'c'));
    let left = ui.add(
        HSplit::new()
            .child(a, Dimension::fixed(1))
            .child(b, Dimension::fill()),
    );
    let root = ui.add(
        VSplit::new()
            .child(left, Dimension::fill())
            .child(c, Dimension::fixed(5)),
    );
    ui.set_root(root);
    let mut tb = TestBackend::new(20, 6);
    draw(&mut ui, &mut tb);
    assert_eq!(ui.rect(left), Rect::new(0, 0, 15, 6));
    assert_eq!(ui.rect(a), Rect::new(0, 0, 15, 1));
    assert_eq!(ui.rect(b), Rect::new(0, 1, 15, 5));
    assert_eq!(ui.rect(c), Rect::new(15, 0, 5, 6));
    assert_eq!(tb.line(0), format!("{}{}", "a".repeat(15), "c".repeat(5)));
}

#[test]
fn auto_children_use_their_own_dimension() {
    let log = Log::default();
    let mut ui = Ui::new();
    let header = ui.add(probe(&log, "h", 'h').size(Dimension::fill(), Dimension::fixed(3)));
    let body = ui.add(probe(&log, "b", 'b'));
    let root = ui.add(HSplit::new().auto(header).child(body, Dimension::fill()));
    ui.set_root(root);
    let mut tb = TestBackend::new(8, 10);
    draw(&mut ui, &mut tb);
    assert_eq!(ui.rect(header), Rect::new(0, 0, 8, 3));
    assert_eq!(ui.rect(body), Rect::new(0, 3, 8, 7));
}

#[test]
fn tiny_terminals_never_panic() {
    let f = fix();
    let mut ui = f.ui;
    for (w, h) in [(0, 0), (1, 0), (0, 1), (1, 1), (2, 2), (3, 1), (1, 3)] {
        let mut tb = TestBackend::new(w, h);
        draw(&mut ui, &mut tb);
        // A float on a tiny screen must not panic either.
        assert!(ui.open_float(f.dialog, FloatOptions::dialog()));
        draw(&mut ui, &mut tb);
        assert!(ui.close_float(f.dialog));
        for id in [f.a, f.b, f.status, f.ok] {
            let r = ui.rect(id);
            assert!(r.is_empty() || Rect::from_size(w, h).contains_rect(r));
        }
    }
}

#[test]
fn conditional_children_take_no_space_and_are_skipped_by_focus() {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a').focusable());
    let b = ui.add(probe(&log, "b", 'b').focusable());
    let c = ui.add(probe(&log, "c", 'c').focusable());
    let cond = ui.add(Conditional::new(b, false));
    let root = ui.add(
        HSplit::new()
            .child(a, Dimension::fixed(1))
            .child(cond, Dimension::fixed(2))
            .child(c, Dimension::fill()),
    );
    ui.set_root(root);
    let mut tb = TestBackend::new(4, 6);
    draw(&mut ui, &mut tb);

    // Hidden: no space, not drawn, not focusable.
    assert_eq!(ui.rect(c), Rect::new(0, 1, 4, 5));
    assert!(ui.rect(b).is_empty());
    assert_eq!(ui.tab_order(), vec![a, c]);
    assert_eq!(ui.hit_test(1, 1), Some(c));
    ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(ui.focused(), Some(c));
    ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(ui.focused(), Some(a));

    // Shown: the layout shifts and the widget joins the Tab order.
    assert!(ui.set_visible(cond, true));
    draw(&mut ui, &mut tb);
    assert_eq!(ui.rect(b), Rect::new(0, 1, 4, 2));
    assert_eq!(ui.rect(c), Rect::new(0, 3, 4, 3));
    assert_eq!(ui.tab_order(), vec![a, b, c]);
    assert!(!ui.set_visible(a, true), "only conditionals can be toggled");
}

#[test]
fn hidden_widgets_receive_no_events() {
    let log = Log::default();
    let mut ui = Ui::new();
    let b = ui.add(probe(&log, "b", 'b').focusable());
    let flag = Rc::new(Cell::new(true));
    let seen = flag.clone();
    let cond = ui.add(Conditional::when(b, move || seen.get()));
    let root = ui.add(HSplit::new().child(cond, Dimension::fill()));
    ui.set_root(root);
    let mut tb = TestBackend::new(6, 3);
    draw(&mut ui, &mut tb);
    assert_eq!(ui.focused(), Some(b));
    ui.dispatch(key('x'));
    assert_eq!(take(&log), vec!["b Char('x')"]);

    flag.set(false);
    ui.dispatch(key('y'));
    ui.dispatch(down(1, 1));
    assert!(take(&log).is_empty(), "hidden widget got events");
    assert_eq!(ui.focused(), None);
}

#[test]
fn child_rects_never_leave_their_parent_even_with_a_misbehaving_container() {
    // A container whose layout hands out a rectangle bigger than its own area.
    struct Greedy(Vec<WidgetId>);
    impl Widget<String> for Greedy {
        fn render(&mut self, _: Rect, _: &mut Buffer, _: &mut RenderCtx<'_>) {}
        fn children(&self) -> &[WidgetId] {
            &self.0
        }
        fn layout(&self, area: Rect, _: &dyn LayoutQuery, out: &mut Vec<(WidgetId, Rect)>) {
            out.push((
                self.0[0],
                Rect::new(area.x, area.y, area.width + 50, area.height + 50),
            ));
        }
    }
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a'));
    let root = ui.add(Greedy(vec![a]));
    ui.set_root(root);
    let mut tb = TestBackend::new(5, 2);
    draw(&mut ui, &mut tb);
    assert_eq!(ui.rect(a), Rect::new(0, 0, 5, 2));
}

// ---- focus ----------------------------------------------------------------------------------

#[test]
fn first_focusable_widget_gets_the_initial_focus() {
    let f = fix();
    assert_eq!(f.ui.focused(), Some(f.a));
    assert_eq!(f.tb.line(0).chars().next(), Some('A'));
}

#[test]
fn tab_and_back_tab_cycle_with_wraparound() {
    let mut f = fix();
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(f.ui.focused(), Some(f.b));
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(f.ui.focused(), Some(f.a), "wraps around");
    f.ui.dispatch(plain(KeyCode::BackTab));
    assert_eq!(f.ui.focused(), Some(f.b), "wraps backwards");
    f.ui.dispatch(Event::<()>::Key(Key::shift(KeyCode::Tab)));
    assert_eq!(f.ui.focused(), Some(f.a), "Shift+Tab also goes back");
    // The focused widget is drawn as focused.
    f.redraw();
    assert_eq!(
        f.tb.line(0),
        format!("{}{}", "A".repeat(20), "b".repeat(20))
    );
    f.ui.dispatch(plain(KeyCode::Tab));
    f.redraw();
    assert_eq!(
        f.tb.line(0),
        format!("{}{}", "a".repeat(20), "B".repeat(20))
    );
}

#[test]
fn tab_is_offered_to_the_focused_widget_first() {
    let mut f = fix();
    *f.ui.get_mut::<Probe>(f.a).unwrap() =
        probe(&f.log, "a", 'a').focusable().on(|ev, _| match ev {
            InputEvent::Key(k) if k.code == KeyCode::Tab => EventResult::Handled,
            _ => EventResult::Ignored,
        });
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(
        f.ui.focused(),
        Some(f.a),
        "a consumed Tab, as an editor does"
    );
    f.ui.set_tab_navigation(false);
    f.ui.dispatch(plain(KeyCode::BackTab));
    assert_eq!(f.ui.focused(), Some(f.a), "navigation disabled");
}

#[test]
fn explicit_focus_order_overrides_document_order() {
    let log = Log::default();
    let mut ui = Ui::new();
    let ids: Vec<WidgetId> = ["a", "b", "c", "d"]
        .iter()
        .map(|n| ui.add(probe(&log, n, 'x').focusable()))
        .collect();
    let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
    let mut split = HSplit::new();
    for &id in &ids {
        split = split.child(id, Dimension::fill());
    }
    // d first, then b; the unlisted a and c follow in document order.
    let root = ui.add(split.focus_order([d, b]));
    ui.set_root(root);
    assert_eq!(ui.tab_order(), vec![d, b, a, c]);
    assert_eq!(ui.focused(), Some(d));
    ui.focus_next();
    assert_eq!(ui.focused(), Some(b));
    ui.focus_prev();
    ui.focus_prev();
    assert_eq!(
        ui.focused(),
        Some(c),
        "wraps to the end of the explicit order"
    );
}

#[test]
fn focus_moves_on_when_the_focused_widget_is_hidden() {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a').focusable());
    let b = ui.add(probe(&log, "b", 'b').focusable());
    let c = ui.add(probe(&log, "c", 'c').focusable());
    let cond = ui.add(Conditional::new(b, true));
    let root = ui.add(
        HSplit::new()
            .child(a, Dimension::fill())
            .child(cond, Dimension::fill())
            .child(c, Dimension::fill()),
    );
    ui.set_root(root);
    assert!(ui.focus(b));
    assert!(ui.set_visible(cond, false));
    assert_eq!(
        ui.focused(),
        Some(c),
        "next focusable after the hidden widget"
    );
    assert!(!ui.focus(b), "cannot focus a hidden widget");
    let stub = ui.add(probe(&log, "stub", 's'));
    assert!(!ui.focus(stub), "non-focusable widgets refuse focus");
}

#[test]
fn keys_bubble_from_the_focused_widget_to_its_ancestors() {
    let log = Log::default();
    let mut ui = Ui::new();
    let inner = ui.add(probe(&log, "inner", 'i').focusable());
    let outer = ui.add(
        probe(&log, "outer", 'o')
            .kids(vec![inner])
            .on(|ev, _| match ev {
                InputEvent::Key(k) if k.code == KeyCode::Char('p') => EventResult::Handled,
                _ => EventResult::Ignored,
            }),
    );
    ui.set_root(outer);
    assert!(ui.dispatch(key('p')));
    assert_eq!(take(&log), vec!["inner Char('p')", "outer Char('p')"]);
    assert!(
        !ui.dispatch(key('z')),
        "unhandled keys do not request a redraw"
    );
    assert_eq!(take(&log), vec!["inner Char('z')", "outer Char('z')"]);
}

#[test]
fn fallback_sees_unhandled_keys_when_no_modal_is_open() {
    let mut f = fix();
    let seen: Log = Log::default();
    let sink = seen.clone();
    f.ui.set_fallback(move |ev, ui| {
        sink.borrow_mut().push(describe(ev));
        if matches!(ev, InputEvent::Key(k) if k.code == KeyCode::Char('q')) {
            ui.quit();
            return EventResult::Handled;
        }
        EventResult::Ignored
    });
    f.ui.dispatch(key('x'));
    assert!(!f.ui.quit_requested());
    f.ui.dispatch(key('q'));
    assert!(f.ui.quit_requested());
    assert_eq!(take(&seen), vec!["Char('x')", "Char('q')"]);

    // A handled event never reaches the fallback.
    *f.ui.get_mut::<Probe>(f.a).unwrap() = probe(&f.log, "a", 'a')
        .focusable()
        .on(|_, _| EventResult::Handled);
    f.ui.dispatch(key('w'));
    assert!(take(&seen).is_empty());
}

#[test]
fn widgets_make_requests_through_their_context() {
    let mut f = fix();
    let dialog = f.dialog;
    let (b, ok) = (f.b, f.ok);
    *f.ui.get_mut::<Probe>(f.a).unwrap() =
        probe(&f.log, "a", 'a')
            .focusable()
            .on(move |ev, ctx| match ev {
                InputEvent::Key(k) if k.code == KeyCode::Char('n') => {
                    ctx.focus_next();
                    EventResult::Handled
                }
                InputEvent::Key(k) if k.code == KeyCode::Char('f') => {
                    ctx.focus(b);
                    EventResult::Handled
                }
                InputEvent::Key(k) if k.code == KeyCode::Char('d') => {
                    ctx.open_float(dialog, FloatOptions::dialog());
                    EventResult::Handled
                }
                InputEvent::Key(k) if k.code == KeyCode::Char('m') => {
                    ctx.emit("hello".to_owned());
                    EventResult::Handled
                }
                _ => EventResult::Ignored,
            });
    f.ui.dispatch(key('n'));
    assert_eq!(f.ui.focused(), Some(f.b));
    f.ui.focus(f.a);
    f.ui.dispatch(key('f'));
    assert_eq!(f.ui.focused(), Some(f.b));
    f.ui.focus(f.a);
    f.ui.dispatch(key('m'));
    assert_eq!(f.ui.take_messages(), vec!["hello".to_owned()]);
    f.ui.dispatch(key('d'));
    assert!(f.ui.is_float_open(f.dialog));
    assert_eq!(f.ui.focused(), Some(ok));
}

#[test]
fn message_handler_receives_messages_and_may_change_the_ui() {
    let mut f = fix();
    let b = f.b;
    *f.ui.get_mut::<Probe>(f.a).unwrap() =
        probe(&f.log, "a", 'a').focusable().on(|ev, ctx| match ev {
            InputEvent::Key(k) if k.code == KeyCode::Char('m') => {
                ctx.emit("go-b".to_owned());
                EventResult::Handled
            }
            _ => EventResult::Ignored,
        });
    let received = Rc::new(RefCell::new(Vec::new()));
    let sink = received.clone();
    f.ui.set_message_handler(move |msg, ui| {
        sink.borrow_mut().push(msg);
        ui.focus(b);
    });
    assert!(f.ui.dispatch(key('m')));
    assert_eq!(*received.borrow(), vec!["go-b".to_owned()]);
    assert_eq!(f.ui.focused(), Some(f.b));
    assert!(f.ui.take_messages().is_empty());
}

// ---- floats and modal focus --------------------------------------------------------------------

#[test]
fn dialog_is_centred_and_drawn_over_the_base() {
    let mut f = fix();
    f.open_dialog();
    // 11×1 centred on 40×10: x = 14, y = 4.
    assert_eq!(f.ui.float_rect(f.dialog), Some(Rect::new(14, 4, 11, 1)));
    assert_eq!(
        f.tb.line(4),
        format!("{}OOOOOcccccc{}", "a".repeat(14), "b".repeat(15))
    );
    assert_eq!(
        f.tb.line(3),
        format!("{}{}", "a".repeat(20), "b".repeat(20))
    );
}

#[test]
fn modal_float_captures_keys_and_tab_stays_inside() {
    let mut f = fix();
    let fallback_calls = Rc::new(Cell::new(0));
    let counter = fallback_calls.clone();
    f.ui.set_fallback(move |_, _| {
        counter.set(counter.get() + 1);
        EventResult::Ignored
    });
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(f.ui.focused(), Some(f.b));
    take(&f.log);
    fallback_calls.set(0);

    f.open_dialog();
    assert_eq!(
        f.ui.focused(),
        Some(f.ok),
        "the dialog's first widget is focused"
    );
    assert!(f.ui.has_modal());

    f.ui.dispatch(key('x'));
    assert_eq!(
        take(&f.log),
        vec!["ok Char('x')"],
        "only the dialog sees keys"
    );
    assert_eq!(
        fallback_calls.get(),
        0,
        "the global fallback is blocked too"
    );

    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(f.ui.focused(), Some(f.cancel));
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(
        f.ui.focused(),
        Some(f.ok),
        "Tab wraps inside the dialog, never to the panes"
    );
    f.ui.dispatch(plain(KeyCode::BackTab));
    assert_eq!(f.ui.focused(), Some(f.cancel));
    assert_eq!(f.ui.tab_order(), vec![f.ok, f.cancel]);

    // The base layer cannot take focus while the dialog is open.
    assert!(!f.ui.focus(f.a));
    assert_eq!(f.ui.focused(), Some(f.cancel));
}

#[test]
fn modal_float_blocks_clicks_outside_and_accepts_clicks_inside() {
    let mut f = fix();
    f.open_dialog();
    take(&f.log);
    click(&mut f.ui, 2, 2); // on pane a
    click(&mut f.ui, 30, 9); // on the status line
    click(&mut f.ui, 39, 0); // far corner
    f.ui.dispatch(mouse(
        MouseKind::Wheel {
            direction: WheelDirection::Down,
            count: 1,
        },
        2,
        2,
    ));
    assert!(
        take(&f.log).is_empty(),
        "outside clicks and wheel must not reach the base"
    );
    assert_eq!(f.ui.focused(), Some(f.ok));

    // A click on a dialog button focuses it and is delivered.
    click(&mut f.ui, 20, 4);
    assert_eq!(f.ui.focused(), Some(f.cancel));
    assert_eq!(
        take(&f.log),
        vec!["cancel Down(Left)@20,4", "cancel Up(Left)@20,4"]
    );
}

#[test]
fn closing_a_modal_float_restores_the_previous_focus() {
    let mut f = fix();
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(f.ui.focused(), Some(f.b));
    f.open_dialog();
    f.ui.dispatch(plain(KeyCode::Tab));
    assert!(f.ui.close_float(f.dialog));
    assert_eq!(
        f.ui.focused(),
        Some(f.b),
        "back on the widget focused before the dialog"
    );
    assert!(!f.ui.has_modal());
    assert!(!f.ui.close_float(f.dialog), "closing twice is a no-op");
    // The base layer works again.
    take(&f.log);
    f.ui.dispatch(key('x'));
    assert_eq!(take(&f.log), vec!["b Char('x')"]);
    f.redraw();
    assert_eq!(
        f.tb.line(4),
        format!("{}{}", "a".repeat(20), "B".repeat(20))
    );
}

#[test]
fn a_float_can_close_itself_with_esc() {
    let mut f = fix();
    *f.ui.get_mut::<Probe>(f.ok).unwrap() = probe(&f.log, "ok", 'o')
        .focusable()
        .size(Dimension::fixed(5), Dimension::fixed(1))
        .on(|ev, ctx| match ev {
            InputEvent::Key(k) if k.code == KeyCode::Esc => {
                ctx.close_enclosing_float();
                EventResult::Handled
            }
            _ => EventResult::Ignored,
        });
    f.ui.dispatch(plain(KeyCode::Tab));
    f.open_dialog();
    f.ui.dispatch(plain(KeyCode::Esc));
    assert!(!f.ui.is_float_open(f.dialog));
    assert_eq!(f.ui.focused(), Some(f.b));
}

#[test]
fn focus_restore_skips_a_previous_widget_hidden_meanwhile() {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(probe(&log, "a", 'a').focusable());
    let b = ui.add(probe(&log, "b", 'b').focusable());
    let c = ui.add(probe(&log, "c", 'c').focusable());
    let cond = ui.add(Conditional::new(b, true));
    let root = ui.add(
        HSplit::new()
            .child(a, Dimension::fill())
            .child(cond, Dimension::fill())
            .child(c, Dimension::fill()),
    );
    ui.set_root(root);
    let dlg = ui.add(
        probe(&log, "dlg", 'd')
            .focusable()
            .size(Dimension::fixed(4), Dimension::fixed(1)),
    );

    assert!(ui.focus(b));
    assert!(ui.open_float(dlg, FloatOptions::dialog()));
    assert_eq!(ui.focused(), Some(dlg));
    assert!(
        ui.set_visible(cond, false),
        "hide the remembered widget while the dialog is open"
    );
    assert!(ui.close_float(dlg));
    assert_eq!(
        ui.focused(),
        Some(c),
        "the next focusable after the hidden widget"
    );

    // Same when the hidden widget is the last one: wrap to the first.
    assert!(ui.set_visible(cond, true));
    assert!(ui.focus(c));
    let cond_c = ui.add(Conditional::new(c, true));
    let root2 = ui.add(
        HSplit::new()
            .child(a, Dimension::fill())
            .child(cond, Dimension::fill())
            .child(cond_c, Dimension::fill()),
    );
    ui.set_root(root2);
    assert!(ui.focus(c));
    assert!(ui.open_float(dlg, FloatOptions::dialog()));
    ui.set_visible(cond_c, false);
    assert!(ui.close_float(dlg));
    assert_eq!(
        ui.focused(),
        Some(a),
        "wraps around to the first focusable widget"
    );
}

#[test]
fn focus_restore_survives_a_removed_previous_widget() {
    let mut f = fix();
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(f.ui.focused(), Some(f.b));
    f.open_dialog();
    assert!(f.ui.remove(f.b));
    assert!(f.ui.close_float(f.dialog));
    assert_eq!(
        f.ui.focused(),
        Some(f.a),
        "falls back to the first focusable widget"
    );
    assert!(!f.ui.contains(f.b));
    assert!(!f.ui.focus(f.b), "stale ids are refused");
}

#[test]
fn stacked_modal_floats_restore_in_order() {
    let mut f = fix();
    let second = f.ui.add(
        probe(&f.log, "second", 'z')
            .focusable()
            .size(Dimension::fixed(4), Dimension::fixed(1)),
    );
    f.ui.dispatch(plain(KeyCode::Tab));
    f.open_dialog();
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(f.ui.focused(), Some(f.cancel));
    assert!(f.ui.open_float(second, FloatOptions::dialog()));
    assert_eq!(f.ui.focused(), Some(second));
    assert_eq!(f.ui.tab_order(), vec![second]);

    // Keys go to the topmost modal only.
    take(&f.log);
    f.ui.dispatch(key('k'));
    assert_eq!(take(&f.log), vec!["second Char('k')"]);

    assert!(f.ui.close_float(second));
    assert_eq!(f.ui.focused(), Some(f.cancel));
    assert!(f.ui.close_float(f.dialog));
    assert_eq!(f.ui.focused(), Some(f.b));
}

#[test]
fn closing_a_lower_float_first_keeps_the_focus_on_the_upper_one() {
    let mut f = fix();
    let second = f.ui.add(probe(&f.log, "second", 'z').focusable());
    f.open_dialog();
    assert!(f.ui.open_float(second, FloatOptions::dialog()));
    assert!(f.ui.close_float(f.dialog), "out-of-order close");
    assert_eq!(f.ui.focused(), Some(second));
    assert!(f.ui.close_float(second));
    // Both floats are gone; focus ends on a live base widget.
    let focused = f.ui.focused().unwrap();
    assert!(focused == f.a || focused == f.b);
}

#[test]
fn dispose_on_close_removes_the_float_widgets() {
    let mut f = fix();
    assert!(f.ui.open_float(f.dialog, FloatOptions::dialog().disposing()));
    assert!(f.ui.close_float(f.dialog));
    assert!(!f.ui.contains(f.dialog));
    assert!(!f.ui.contains(f.ok));
    assert!(!f.ui.contains(f.cancel));
    assert_eq!(f.ui.focused(), Some(f.a));
    // Slots are reused but old ids stay stale.
    let fresh = f.ui.add(probe(&f.log, "new", 'n'));
    assert!(f.ui.contains(fresh));
    assert!(!f.ui.contains(f.dialog));
}

#[test]
fn float_focus_option_picks_the_initial_widget() {
    let mut f = fix();
    let opts = FloatOptions::dialog().with_focus(FloatFocus::Widget(f.cancel));
    assert!(f.ui.open_float(f.dialog, opts));
    assert_eq!(f.ui.focused(), Some(f.cancel));
    assert!(f.ui.close_float(f.dialog));
    assert_eq!(f.ui.focused(), Some(f.a));

    // A widget outside the float is not accepted: the first focusable one is used instead.
    let opts = FloatOptions::dialog().with_focus(FloatFocus::Widget(f.b));
    assert!(f.ui.open_float(f.dialog, opts));
    assert_eq!(f.ui.focused(), Some(f.ok));
    assert!(f.ui.close_float(f.dialog));

    // A non-modal float may take focus too; closing it gives the focus back.
    let opts = FloatOptions::popup(Placement::Center).with_focus(FloatFocus::First);
    assert!(f.ui.open_float(f.dialog, opts));
    assert_eq!(f.ui.focused(), Some(f.ok));
    assert!(!f.ui.has_modal());
    assert!(f.ui.close_float(f.dialog));
    assert_eq!(f.ui.focused(), Some(f.a));
}

#[test]
fn open_float_rejects_widgets_that_are_already_placed() {
    let mut f = fix();
    assert!(
        !f.ui.open_float(f.a, FloatOptions::dialog()),
        "part of the base layout"
    );
    assert!(
        !f.ui
            .open_float(f.ui.root().unwrap(), FloatOptions::dialog())
    );
    assert!(f.ui.open_float(f.dialog, FloatOptions::dialog()));
    assert!(
        !f.ui.open_float(f.dialog, FloatOptions::dialog()),
        "already open"
    );
    assert!(
        !f.ui.open_float(f.ok, FloatOptions::dialog()),
        "inside an open float"
    );
}

#[test]
fn a_modal_float_without_focusable_widgets_still_blocks_the_base() {
    let mut f = fix();
    let note =
        f.ui.add(probe(&f.log, "note", 'n').size(Dimension::fixed(6), Dimension::fixed(2)));
    assert!(f.ui.open_float(note, FloatOptions::dialog()));
    assert_eq!(f.ui.focused(), None);
    take(&f.log);
    f.ui.dispatch(key('x'));
    assert_eq!(
        take(&f.log),
        vec!["note Char('x')"],
        "the float root gets the keys"
    );
    assert!(f.ui.close_float(note));
    assert_eq!(f.ui.focused(), Some(f.a));
}

#[test]
fn resizing_recentres_floats() {
    let mut f = fix();
    f.open_dialog();
    assert!(f.ui.dispatch(Event::<()>::Resize(60, 20)));
    f.tb.resize(60, 20);
    f.redraw();
    assert_eq!(f.ui.float_rect(f.dialog), Some(Rect::new(24, 9, 11, 1)));
}

// ---- non-modal popups and cursor anchoring ------------------------------------------------------

#[test]
fn non_modal_popup_has_first_refusal_and_lets_other_keys_fall_through() {
    let mut f = fix();
    let popup = f.ui.add(
        probe(&f.log, "pop", 'p')
            .size(Dimension::fixed(6), Dimension::fixed(2))
            .on(|ev, ctx| match ev {
                InputEvent::Key(k) if k.code == KeyCode::Down => EventResult::Handled,
                InputEvent::Key(k) if k.code == KeyCode::Esc => {
                    ctx.close_enclosing_float();
                    EventResult::Handled
                }
                _ => EventResult::Ignored,
            }),
    );
    assert!(f.ui.open_float(
        popup,
        FloatOptions::popup(Placement::Anchored { x: 3, y: 1 })
    ));
    assert_eq!(f.ui.focused(), Some(f.a), "a popup does not take the focus");
    assert!(!f.ui.has_modal());
    take(&f.log);

    f.ui.dispatch(plain(KeyCode::Down));
    assert_eq!(take(&f.log), vec!["pop Down"], "the popup consumed Down");
    f.ui.dispatch(key('x'));
    assert_eq!(
        take(&f.log),
        vec!["pop Char('x')", "a Char('x')"],
        "x fell through to the pane"
    );
    f.ui.dispatch(plain(KeyCode::Tab));
    assert_eq!(
        f.ui.focused(),
        Some(f.b),
        "Tab navigation still works under a popup"
    );
    f.ui.dispatch(plain(KeyCode::Esc));
    assert!(!f.ui.is_float_open(popup));
    assert_eq!(
        f.ui.focused(),
        Some(f.b),
        "closing a popup that never took focus changes nothing"
    );
}

#[test]
fn cursor_anchored_popup_follows_the_cursor_and_flips_near_edges() {
    let mut f = fix();
    *f.ui.get_mut::<Probe>(f.a).unwrap() = probe(&f.log, "a", 'a').focusable().cursor(3, 1);
    *f.ui.get_mut::<Probe>(f.b).unwrap() = probe(&f.log, "b", 'b').focusable().cursor(17, 8);
    let popup =
        f.ui.add(probe(&f.log, "pop", 'p').size(Dimension::fixed(6), Dimension::fixed(3)));
    assert!(f.ui.open_float(popup, FloatOptions::popup(Placement::Cursor)));
    f.redraw();
    // Cursor at (3, 1): below it.
    assert_eq!(f.tb.cursor(), Some((3, 1)));
    assert_eq!(f.ui.float_rect(popup), Some(Rect::new(3, 2, 6, 3)));
    assert_eq!(
        f.tb.line(2),
        format!("{}{}{}", "AAA", "pppppp", "A".repeat(11) + &"b".repeat(20))
    );

    // Move the focus to b whose cursor is at screen (37, 8): near the bottom-right corner, the
    // popup flips above the cursor and shifts left.
    f.ui.dispatch(plain(KeyCode::Tab));
    f.redraw();
    assert_eq!(f.tb.cursor(), Some((37, 8)));
    assert_eq!(f.ui.float_rect(popup), Some(Rect::new(34, 5, 6, 3)));
}

#[test]
fn cursor_is_reported_only_for_the_focused_widget_inside_its_rect() {
    let mut f = fix();
    assert_eq!(f.tb.cursor(), None, "no cursor without a cursor_position");
    *f.ui.get_mut::<Probe>(f.a).unwrap() = probe(&f.log, "a", 'a').focusable().cursor(25, 1);
    f.redraw();
    assert_eq!(f.tb.cursor(), None, "outside the widget's area: hidden");
    *f.ui.get_mut::<Probe>(f.a).unwrap() = probe(&f.log, "a", 'a').focusable().cursor(4, 2);
    f.redraw();
    assert_eq!(f.tb.cursor(), Some((4, 2)));
}

// ---- hit-testing and mouse routing --------------------------------------------------------------

#[test]
fn hit_testing_prefers_the_topmost_float_and_honours_z_order() {
    let mut f = fix();
    let f1 = f.ui.add(probe(&f.log, "f1", '1'));
    let f2 = f.ui.add(probe(&f.log, "f2", '2'));
    let f3 = f.ui.add(probe(&f.log, "f3", '3'));
    let popup = |rect| FloatOptions::popup(Placement::Fixed(rect));
    assert!(f.ui.open_float(f1, popup(Rect::new(2, 2, 10, 4))));
    assert!(f.ui.open_float(f2, popup(Rect::new(6, 4, 10, 4))));
    // Opened last but with a lower z: drawn below f1 and f2.
    assert!(f.ui.open_float(f3, popup(Rect::new(0, 0, 40, 10)).with_z(-1)));
    assert_eq!(f.ui.floats(), vec![f3, f1, f2]);
    f.redraw();

    assert_eq!(
        f.ui.hit_test(7, 5),
        Some(f2),
        "overlap: the later float wins"
    );
    assert_eq!(f.ui.hit_test(3, 3), Some(f1));
    assert_eq!(
        f.ui.hit_test(1, 1),
        Some(f3),
        "z = -1 float covers the base"
    );
    assert_eq!(f.ui.hit_test(30, 8), Some(f3));
    // Rendering agrees: f2 is drawn over f1 in the overlap.
    assert_eq!(f.tb.line(4).chars().nth(7), Some('2'));
    assert_eq!(f.tb.line(3).chars().nth(7), Some('1'));

    // Routing: the click is delivered to the topmost widget (f2), not to f1 or the base.
    take(&f.log);
    f.ui.dispatch(down(7, 5));
    assert_eq!(take(&f.log), vec!["f2 Down(Left)@7,5"]);
}

#[test]
fn hit_testing_in_the_base_layout_finds_the_deepest_widget() {
    let f = fix();
    assert_eq!(f.ui.hit_test(0, 0), Some(f.a));
    assert_eq!(f.ui.hit_test(19, 8), Some(f.a));
    assert_eq!(f.ui.hit_test(20, 0), Some(f.b));
    assert_eq!(f.ui.hit_test(5, 9), Some(f.status));
    assert_eq!(f.ui.hit_test(40, 0), None);
    assert_eq!(f.ui.hit_test(0, 10), None);
}

#[test]
fn hit_rects_come_from_the_previous_render() {
    let mut f = fix();
    let (x, y) = (30, 2);
    assert_eq!(f.ui.hit_test(x, y), Some(f.b));
    // Open a float: until the next render the old map is used.
    assert!(f.ui.open_float(
        f.dialog,
        FloatOptions::popup(Placement::Fixed(Rect::new(25, 0, 10, 5)))
    ));
    assert_eq!(f.ui.hit_test(x, y), Some(f.b), "not rendered yet");
    f.redraw();
    let hit = f.ui.hit_test(x, y);
    assert!(
        hit == Some(f.ok) || hit == Some(f.cancel),
        "the float covers the point after a render, got {hit:?}"
    );
}

#[test]
fn extra_hit_rects_route_to_their_widget() {
    let mut f = fix();
    // A "shadow" one row below pane a's area is registered by the status widget.
    let status = f.status;
    *f.ui.get_mut::<Probe>(status).unwrap() = {
        let mut p = probe(&f.log, "s", 's');
        p.extra_hit = Some(Rect::new(0, 8, 5, 1));
        p
    };
    f.redraw();
    assert_eq!(f.ui.hit_test(2, 8), Some(f.status));
    assert_eq!(f.ui.hit_test(6, 8), Some(f.a));
}

#[test]
fn clicking_focuses_on_mouse_up_by_default() {
    let mut f = fix();
    take(&f.log);
    f.ui.dispatch(down(25, 2));
    assert_eq!(
        f.ui.focused(),
        Some(f.a),
        "not yet: focus follows the release"
    );
    f.ui.dispatch(up(25, 2));
    assert_eq!(f.ui.focused(), Some(f.b));
    // Clicking a non-focusable widget changes nothing.
    click(&mut f.ui, 5, 9);
    assert_eq!(f.ui.focused(), Some(f.b));
}

#[test]
fn focus_on_click_can_be_down_or_never() {
    let mut f = fix();
    f.ui.set_focus_on_click(FocusOnClick::Down);
    f.ui.dispatch(down(25, 2));
    assert_eq!(f.ui.focused(), Some(f.b));
    f.ui.dispatch(up(25, 2));

    f.ui.set_focus_on_click(FocusOnClick::Never);
    click(&mut f.ui, 2, 2);
    assert_eq!(f.ui.focused(), Some(f.b));
}

#[test]
fn focus_changes_before_the_widget_sees_the_click() {
    let mut f = fix();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    *f.ui.get_mut::<Probe>(f.b).unwrap() = probe(&f.log, "b", 'b').focusable().on(move |_, ctx| {
        sink.borrow_mut().push(ctx.is_focused());
        EventResult::Ignored
    });
    click(&mut f.ui, 25, 2);
    assert_eq!(
        *seen.borrow(),
        vec![false, true],
        "down: unfocused; up: already focused"
    );
}

#[test]
fn clicks_bubble_to_a_focusable_ancestor_for_focus() {
    let log = Log::default();
    let mut ui = Ui::new();
    let label = ui.add(probe(&log, "label", 'l'));
    let field = ui.add(probe(&log, "field", 'f').focusable().kids(vec![label]));
    let other = ui.add(probe(&log, "other", 'o').focusable());
    let root = ui.add(
        HSplit::new()
            .child(other, Dimension::fixed(1))
            .child(field, Dimension::fill()),
    );
    ui.set_root(root);
    let mut tb = TestBackend::new(6, 4);
    draw(&mut ui, &mut tb);
    assert_eq!(ui.focused(), Some(other));
    click(&mut ui, 2, 2);
    assert_eq!(
        ui.focused(),
        Some(field),
        "the label is not focusable; its parent is"
    );
}

#[test]
fn a_handled_press_captures_the_mouse_until_release() {
    let mut f = fix();
    *f.ui.get_mut::<Probe>(f.a).unwrap() =
        probe(&f.log, "a", 'a').focusable().on(|ev, _| match ev {
            InputEvent::Mouse(m)
                if matches!(
                    m.kind,
                    MouseKind::Down(_) | MouseKind::Drag(_) | MouseKind::Up(_)
                ) =>
            {
                EventResult::Handled
            }
            _ => EventResult::Ignored,
        });
    take(&f.log);
    f.ui.dispatch(down(5, 2));
    f.ui.dispatch(drag(30, 3)); // over pane b
    f.ui.dispatch(drag(39, 9)); // over the status line
    f.ui.dispatch(up(30, 3));
    assert_eq!(
        take(&f.log),
        vec![
            "a Down(Left)@5,2",
            "a Drag(Left)@30,3",
            "a Drag(Left)@39,9",
            "a Up(Left)@30,3"
        ],
        "everything until the release went to the pane that took the press"
    );
    assert_eq!(
        f.ui.focused(),
        Some(f.a),
        "focus follows the captured widget on release"
    );

    // After the release routing is by position again.
    f.ui.dispatch(down(30, 3));
    assert_eq!(take(&f.log), vec!["b Down(Left)@30,3"]);
}

#[test]
fn an_unhandled_press_does_not_capture() {
    let mut f = fix();
    take(&f.log);
    f.ui.dispatch(down(5, 2)); // a ignores it
    f.ui.dispatch(drag(30, 3));
    assert_eq!(take(&f.log), vec!["a Down(Left)@5,2", "b Drag(Left)@30,3"]);
}

#[test]
fn capture_is_dropped_when_the_widget_disappears_or_a_new_press_arrives() {
    let mut f = fix();
    *f.ui.get_mut::<Probe>(f.a).unwrap() = probe(&f.log, "a", 'a')
        .focusable()
        .on(|_, _| EventResult::Handled);
    f.ui.dispatch(down(5, 2));
    assert!(f.ui.remove(f.a));
    take(&f.log);
    f.ui.dispatch(drag(30, 3));
    assert_eq!(
        take(&f.log),
        vec!["b Drag(Left)@30,3"],
        "removed capture target: routed by position"
    );

    // A lost release: the next press is routed normally.
    *f.ui.get_mut::<Probe>(f.b).unwrap() = probe(&f.log, "b", 'b')
        .focusable()
        .on(|_, _| EventResult::Handled);
    f.ui.dispatch(down(30, 3));
    f.ui.dispatch(down(5, 9));
    assert_eq!(take(&f.log), vec!["b Down(Left)@30,3", "s Down(Left)@5,9"]);
}

#[test]
fn wheel_events_are_routed_by_position_without_capture_or_focus() {
    let mut f = fix();
    take(&f.log);
    let wheel = mouse(
        MouseKind::Wheel {
            direction: WheelDirection::Up,
            count: 3,
        },
        25,
        2,
    );
    f.ui.dispatch(wheel);
    assert_eq!(
        take(&f.log),
        vec!["b Wheel { direction: Up, count: 3 }@25,2"]
    );
    assert_eq!(f.ui.focused(), Some(f.a));
    f.ui.dispatch(drag(5, 2));
    assert_eq!(
        take(&f.log),
        vec!["a Drag(Left)@5,2"],
        "no capture was started"
    );
}

// ---- event loop integration ---------------------------------------------------------------------

struct Script(VecDeque<ct::Event>);

impl EventSource for Script {
    fn read(&mut self) -> io::Result<Option<ct::Event>> {
        Ok(self.0.pop_front())
    }
}

#[test]
fn ui_runs_inside_the_event_loop() {
    let mut f = fix();
    let mut lp = EventLoop::<(), _>::new(TestBackend::new(40, 10)).unwrap();
    lp.spawn_input(Script(
        [ct::Event::Key(ct::KeyEvent::new(
            ct::KeyCode::Tab,
            ct::KeyModifiers::NONE,
        ))]
        .into(),
    ));
    lp.run(&mut f.ui).unwrap();
    assert_eq!(f.ui.focused(), Some(f.b));
    let lines = lp.backend().lines();
    assert_eq!(lines[0], format!("{}{}", "a".repeat(20), "B".repeat(20)));
    assert!(
        lp.frames_rendered() >= 2,
        "initial frame + the one after Tab"
    );
}

#[test]
fn quit_request_ends_the_loop() {
    let mut f = fix();
    f.ui.set_fallback(|ev, ui| match ev {
        InputEvent::Key(k) if k.code == KeyCode::Char('q') => {
            ui.quit();
            EventResult::Handled
        }
        _ => EventResult::Ignored,
    });
    let mut lp = EventLoop::<(), _>::new(TestBackend::new(40, 10)).unwrap();
    lp.spawn_input(Script(
        [ct::Event::Key(ct::KeyEvent::new(
            ct::KeyCode::Char('q'),
            ct::KeyModifiers::NONE,
        ))]
        .into(),
    ));
    lp.run(&mut f.ui).unwrap();
    assert!(f.ui.should_quit());
}

#[test]
fn a_widget_can_quit_through_its_context() {
    let mut f = fix();
    *f.ui.get_mut::<Probe>(f.a).unwrap() = probe(&f.log, "a", 'a').focusable().on(|_, ctx| {
        ctx.quit();
        EventResult::Handled
    });
    assert!(!f.ui.quit_requested());
    f.ui.dispatch(key('x'));
    assert!(f.ui.quit_requested());
}

// ---- arena ----------------------------------------------------------------------------------------

#[test]
fn ids_are_generational_and_downcasting_checks_the_type() {
    let mut f = fix();
    assert!(f.ui.get::<Probe>(f.a).is_some());
    assert!(f.ui.get::<HSplit>(f.a).is_none(), "wrong type");
    let old = f.status;
    assert!(f.ui.remove(old));
    assert!(!f.ui.remove(old));
    let reused = f.ui.add(probe(&f.log, "x", 'x'));
    assert_ne!(reused, old, "a reused slot gets a new generation");
    assert!(f.ui.get::<Probe>(old).is_none());
    assert!(f.ui.get::<Probe>(reused).is_some());
}

#[test]
fn remove_takes_the_whole_subtree() {
    let mut f = fix();
    let panes = f.ui.parent(f.a).unwrap();
    assert!(f.ui.remove(panes));
    assert!(!f.ui.contains(f.a) && !f.ui.contains(f.b));
    f.redraw();
    // The root still lists the removed child; it is skipped and the status line moves up.
    assert_eq!(f.ui.rect(f.status), Rect::new(0, 0, 40, 1));
    assert_eq!(f.ui.focused(), None);
}

// ---- random layouts -------------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Tree {
    Leaf(Dimension, Dimension),
    Split(bool, Vec<(Option<Dimension>, bool, Tree)>),
}

fn arb_dim() -> impl Strategy<Value = Dimension> {
    (0u16..12, 0u16..20, 0u16..30, 0u16..4).prop_map(|(a, b, c, w)| Dimension::new(a, b, c, w))
}

fn arb_tree() -> impl Strategy<Value = Tree> {
    let leaf = (arb_dim(), arb_dim()).prop_map(|(w, h)| Tree::Leaf(w, h));
    leaf.prop_recursive(3, 20, 4, |inner| {
        (
            any::<bool>(),
            prop::collection::vec((prop::option::of(arb_dim()), any::<bool>(), inner), 0..4),
        )
            .prop_map(|(horizontal, kids)| Tree::Split(horizontal, kids))
    })
}

/// Builds `tree` in `ui`; records every `(parent, child)` edge and returns the node's id.
fn build(
    ui: &mut Ui<String>,
    log: &Log,
    tree: &Tree,
    edges: &mut Vec<(WidgetId, WidgetId)>,
) -> WidgetId {
    match tree {
        Tree::Leaf(w, h) => ui.add(probe(log, "leaf", 'x').focusable().size(*w, *h)),
        Tree::Split(horizontal, kids) => {
            let mut children = Vec::new();
            for (dim, visible, kid) in kids {
                let id = build(ui, log, kid, edges);
                let cond = ui.add(Conditional::new(id, *visible));
                edges.push((cond, id));
                children.push((*dim, cond));
            }
            let id = if *horizontal {
                let mut split = VSplit::new();
                for (dim, id) in &children {
                    split = match dim {
                        Some(d) => split.child(*id, *d),
                        None => split.auto(*id),
                    };
                }
                ui.add(split)
            } else {
                let mut split = HSplit::new();
                for (dim, id) in &children {
                    split = match dim {
                        Some(d) => split.child(*id, *d),
                        None => split.auto(*id),
                    };
                }
                ui.add(split)
            };
            for (_, cond) in &children {
                edges.push((id, *cond));
            }
            id
        }
    }
}

proptest! {
    /// Whatever the tree and the terminal size: every drawn child lies inside its parent, siblings
    /// never overlap, hidden children are not drawn, and rendering never panics.
    #[test]
    fn random_layouts_stay_inside_and_disjoint(
        tree in arb_tree(),
        w in 0u16..60,
        h in 0u16..30,
    ) {
        let log = Log::default();
        let mut ui = Ui::new();
        let mut edges = Vec::new();
        let root = build(&mut ui, &log, &tree, &mut edges);
        ui.set_root(root);
        let mut buf = Buffer::new(w, h);
        ui.render(&mut buf);

        let screen = Rect::from_size(w, h);
        prop_assert!(ui.rect(root).is_empty() || screen.contains_rect(ui.rect(root)));
        for &(parent, child) in &edges {
            let (pr, cr) = (ui.rect(parent), ui.rect(child));
            prop_assert!(cr.is_empty() || pr.contains_rect(cr), "{cr:?} escapes {pr:?}");
            if !ui.is_visible(child) {
                prop_assert!(cr.is_empty());
            }
        }
        for (i, &(p1, c1)) in edges.iter().enumerate() {
            for &(p2, c2) in &edges[i + 1..] {
                if p1 == p2 {
                    let (r1, r2) = (ui.rect(c1), ui.rect(c2));
                    prop_assert!(r1.intersection(r2).is_empty(), "siblings overlap: {r1:?} {r2:?}");
                }
            }
        }
        // Every focusable widget in the Tab order is drawn.
        for id in ui.tab_order() {
            prop_assert!(ui.is_visible(id));
        }
    }
}
