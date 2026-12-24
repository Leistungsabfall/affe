//! Tests for the focus-change hook, the style context, the focused-widget query and the delivery
//! of outside mouse events to a modal float's root.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use super::*;
use crate::mouse::MouseButton;
use crate::widget::{HSplit, VSplit};

type Log = Rc<RefCell<Vec<String>>>;

struct Hook {
    name: &'static str,
    log: Log,
    focusable: bool,
    context: Option<&'static str>,
    outside: bool,
    kids: Vec<WidgetId>,
    /// Style class resolved in `render`; the result is written into the buffer as a background.
    class: Option<&'static str>,
    /// Request to run when the focus arrives.
    on_focus: Option<fn(&mut EventCtx<'_, String>)>,
}

fn hook(log: &Log, name: &'static str) -> Hook {
    Hook {
        name,
        log: log.clone(),
        focusable: true,
        context: None,
        outside: false,
        kids: Vec::new(),
        class: None,
        on_focus: None,
    }
}

impl Widget<String> for Hook {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        if let Some(class) = self.class {
            buf.fill(area, ctx.style(class));
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, String>) -> EventResult {
        let what = match event {
            InputEvent::Key(k) => format!("key {:?}", k.code),
            InputEvent::Mouse(m) => format!("mouse {:?}@{},{}", m.kind, m.x, m.y),
            InputEvent::Paste(_) => "paste".to_owned(),
        };
        self.log.borrow_mut().push(format!(
            "{} {what} (focus {:?})",
            self.name,
            ctx.focused_widget().is_some()
        ));
        EventResult::Ignored
    }

    fn on_focus_changed(&mut self, focused: bool, ctx: &mut EventCtx<'_, String>) {
        self.log
            .borrow_mut()
            .push(format!("{} focus {focused}", self.name));
        if focused && let Some(f) = self.on_focus {
            f(ctx);
        }
    }

    fn is_focusable(&self) -> bool {
        self.focusable
    }

    fn style_context(&self) -> Option<&str> {
        self.context
    }

    fn wants_outside_mouse(&self) -> bool {
        self.outside
    }

    fn children(&self) -> &[WidgetId] {
        &self.kids
    }
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

fn draw(ui: &mut Ui<String>) -> Buffer {
    let mut buf = Buffer::new(20, 6);
    ui.render(&mut buf);
    buf
}

fn tab() -> Event<()> {
    Event::Key(Key::plain(KeyCode::Tab))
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

#[test]
fn focus_hook_reports_every_focus_move_once() {
    let log = Log::default();
    let mut ui = Ui::new();
    let a = ui.add(hook(&log, "a"));
    let b = ui.add(hook(&log, "b"));
    let root = ui.add(
        HSplit::new()
            .child(a, Dimension::fill())
            .child(b, Dimension::fill()),
    );
    ui.set_root(root);

    draw(&mut ui);
    assert_eq!(take(&log), ["a focus true"], "initial focus is reported");
    draw(&mut ui);
    assert!(take(&log).is_empty(), "no move, no call");

    ui.dispatch(tab());
    assert_eq!(
        take(&log),
        ["a key Tab (focus true)", "a focus false", "b focus true"]
    );

    // Programmatic focus changes are reported too (at the next dispatch or render).
    assert!(ui.focus(a));
    draw(&mut ui);
    assert_eq!(take(&log), ["b focus false", "a focus true"]);
}

#[test]
fn focus_hook_runs_for_floats_and_requests_apply() {
    let log = Log::default();
    let mut ui = Ui::new();
    let base = ui.add(hook(&log, "base"));
    ui.set_root(base);
    let mut field = hook(&log, "field");
    // Moving focus onward from the hook proves requests made in the hook are applied.
    field.on_focus = Some(|ctx| ctx.emit("field focused".to_owned()));
    let dialog = ui.add(field);
    draw(&mut ui);
    take(&log);

    ui.open_float(dialog, FloatOptions::dialog());
    draw(&mut ui);
    assert_eq!(take(&log), ["base focus false", "field focus true"]);
    assert_eq!(ui.take_messages(), ["field focused"]);

    ui.close_float(dialog);
    draw(&mut ui);
    assert_eq!(take(&log), ["field focus false", "base focus true"]);
}

#[test]
fn style_context_applies_to_descendants_only() {
    let log = Log::default();
    let mut ui = Ui::new();
    ui.set_stylesheet(
        Stylesheet::from_rules([
            ("", "#ccc bg:#333"),
            ("dialog.body", "#fff bg:#777"),
            ("dialog.body text-area", "bg:#333"),
            ("text-area", "#0f0"),
        ])
        .unwrap(),
    );
    let mut child = hook(&log, "child");
    child.class = Some("class:text-area");
    let child = ui.add(child);
    let mut outer = hook(&log, "outer");
    outer.context = Some("dialog.body");
    outer.class = Some("class:text-area");
    outer.kids = vec![child];
    let outer = ui.add(outer);
    ui.set_root(outer);

    let buf = draw(&mut ui);
    // The outer widget does not see its own context: only `text-area`.
    let own = Style::parse("#ccc bg:#333 #0f0").unwrap();
    assert_eq!(buf.style_at(0, 0), own.merge(Style::new()));
    // The child (given the whole area by the default layout) resolves inside `dialog.body`.
    let inside = Style::parse("#fff bg:#777 bg:#333 #0f0").unwrap();
    assert_eq!(ui.rect(child), Rect::from_size(20, 6));
    // The child draws after (on top of) its parent.
    assert_eq!(buf.style_at(0, 0), inside);
}

#[test]
fn modal_root_can_hear_outside_mouse_events() {
    let log = Log::default();
    let mut ui = Ui::new();
    let base = ui.add(hook(&log, "base"));
    ui.set_root(base);
    let mut menu = hook(&log, "menu");
    menu.outside = true;
    let menu = ui.add(menu);
    let silent = ui.add(hook(&log, "silent"));
    draw(&mut ui);
    take(&log);

    ui.open_float(
        menu,
        FloatOptions::dialog().with_placement(Placement::Fixed(Rect::new(2, 2, 4, 2))),
    );
    draw(&mut ui);
    take(&log);

    ui.dispatch(mouse(MouseKind::Down(MouseButton::Left), 15, 4));
    let events = take(&log);
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(
        events[0].starts_with("menu mouse Down(Left)@15,4"),
        "{events:?}"
    );

    // A modal float that did not opt in still swallows silently.
    ui.close_float(menu);
    ui.open_float(
        silent,
        FloatOptions::dialog().with_placement(Placement::Fixed(Rect::new(2, 2, 4, 2))),
    );
    draw(&mut ui);
    take(&log);
    ui.dispatch(mouse(MouseKind::Down(MouseButton::Left), 15, 4));
    assert!(take(&log).is_empty());
}

#[test]
fn explicit_size_hints_do_not_leak_across_the_axis() {
    use crate::widgets::Label;
    // A row whose second cell is explicitly `fill()` wide must still be one row tall when asked
    // for its height (it used to report an unbounded height and swallow the screen).
    let mut ui: Ui<String> = Ui::new();
    let a = ui.add(Label::new("a"));
    let b = ui.add(Label::new("b"));
    let row = ui.add(VSplit::new().auto(a).child(b, Dimension::fill()));
    let tail = ui.add(Label::new("tail"));
    let root = ui.add(HSplit::new().auto(row).auto(tail));
    ui.set_root(root);
    draw(&mut ui);
    assert_eq!(ui.rect(row).height, 1);
    assert_eq!(ui.rect(tail), Rect::new(0, 1, 20, 1));
}
