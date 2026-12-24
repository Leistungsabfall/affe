//! Two panes, a status line, a toggleable modal dialog and a cursor-anchored popup.
//!
//! Run with `cargo run -p igel --example panes`.
//!
//! - `Tab` / `Shift+Tab` (or a click) move the focus between the panes; arrow keys move the text
//!   cursor of the focused pane; dragging with the mouse moves it too.
//! - `f` opens a modal dialog. While it is open Tab only cycles its two buttons, clicks outside it
//!   do nothing, and closing it (Enter on a button, Esc or `f`) returns the focus to the pane you
//!   came from.
//! - `p` toggles a non-modal popup anchored at the focused pane's cursor: it flips above the cursor
//!   near the bottom edge and keys fall through to the pane while it is open.
//! - `q` or Ctrl+C quits.
//!
//! The widgets here (`Frame`, `Pane`, `Label`, `Button`, ...) are throwaway demo code: the real
//! widget set is built in a later task. What this example exercises is the composition layer:
//! `HSplit`/`VSplit`, `Ui` focus handling, floats and mouse routing, styled through a `Stylesheet`.

use std::io;

use igel::style::Stylesheet;
use igel::{
    Axis, Buffer, CrosstermSource, Dimension, EventCtx, EventLoop, EventResult, FloatOptions,
    HSplit, InputEvent, Key, KeyCode, LayoutQuery, MouseKind, Placement, Rect, RenderCtx, Terminal,
    Ui, VSplit, Widget, WidgetId, str_width,
};

/// Application messages: widgets report what happened and the message handler shows it.
type Msg = String;

/// A bordered box around one child; the border lights up while anything inside has the focus.
struct Frame {
    title: &'static str,
    child: [WidgetId; 1],
    /// Esc / `f` close the float this frame is the root of (for the dialog).
    closable: bool,
}

impl Widget<Msg> for Frame {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style(if ctx.has_focus_within() {
            "class:frame.focused"
        } else {
            "class:frame"
        });
        buf.fill(area, style);
        if area.width < 2 || area.height < 2 {
            return;
        }
        let inner = usize::from(area.width) - 2;
        let (x, last) = (area.x, area.y + area.height - 1);
        buf.set_string(x, area.y, &format!("┌{}┐", "─".repeat(inner)), style);
        buf.set_string(x, last, &format!("└{}┘", "─".repeat(inner)), style);
        for y in area.y + 1..last {
            buf.set_string(x, y, "│", style);
            buf.set_string(x + area.width - 1, y, "│", style);
        }
        let title = format!(" {} ", self.title);
        if str_width(&title) + 4 <= usize::from(area.width) {
            buf.set_string(x + 2, area.y, &title, style.merge(ctx.style("bold")));
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, Msg>) -> EventResult {
        match event {
            InputEvent::Key(k) if self.closable && is_close_key(*k) => {
                ctx.close_enclosing_float();
                EventResult::Handled
            }
            InputEvent::Key(k) if self.closable && *k == Key::ctrl(KeyCode::Char('c')) => {
                ctx.quit();
                EventResult::Handled
            }
            _ => EventResult::Ignored,
        }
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

    fn layout(&self, area: Rect, _: &dyn LayoutQuery, out: &mut Vec<(WidgetId, Rect)>) {
        out.push((self.child[0], area.inset(1)));
    }
}

fn is_close_key(key: Key) -> bool {
    key == Key::plain(KeyCode::Esc) || key == Key::char('f')
}

/// A focusable text area with a movable cursor.
struct Pane {
    name: &'static str,
    lines: &'static [&'static str],
    cursor: (u16, u16),
}

impl Pane {
    fn status(&self) -> String {
        format!(
            "{} pane: cursor at {},{}",
            self.name, self.cursor.0, self.cursor.1
        )
    }

    fn move_to(&mut self, area: Rect, x: i32, y: i32) {
        self.cursor.0 = x.clamp(0, i32::from(area.width.max(1)) - 1) as u16;
        self.cursor.1 = y.clamp(0, i32::from(area.height.max(1)) - 1) as u16;
    }
}

impl Widget<Msg> for Pane {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style("class:pane");
        buf.fill(area, style);
        for (row, line) in self.lines.iter().take(usize::from(area.height)).enumerate() {
            let clipped: String = line.chars().take(usize::from(area.width)).collect();
            buf.set_string(area.x, area.y + row as u16, &clipped, style);
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, Msg>) -> EventResult {
        let area = ctx.area();
        let (cx, cy) = (i32::from(self.cursor.0), i32::from(self.cursor.1));
        match event {
            InputEvent::Key(k) => {
                let (dx, dy) = match k.code {
                    KeyCode::Left => (-1, 0),
                    KeyCode::Right => (1, 0),
                    KeyCode::Up => (0, -1),
                    KeyCode::Down => (0, 1),
                    _ => return EventResult::Ignored,
                };
                self.move_to(area, cx + dx, cy + dy);
            }
            // Pressing and dragging place the cursor. Handling the press makes the pane capture
            // the mouse, so the drag keeps working outside the pane.
            InputEvent::Mouse(m) if matches!(m.kind, MouseKind::Down(_) | MouseKind::Drag(_)) => {
                self.move_to(
                    area,
                    i32::from(m.x) - i32::from(area.x),
                    i32::from(m.y) - i32::from(area.y),
                );
            }
            InputEvent::Mouse(m) if matches!(m.kind, MouseKind::Up(_)) => {}
            _ => return EventResult::Ignored,
        }
        ctx.emit(self.status());
        EventResult::Handled
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn cursor_position(&self, area: Rect) -> Option<(u16, u16)> {
        Some((area.x + self.cursor.0, area.y + self.cursor.1))
    }
}

/// Static text.
struct Label {
    lines: Vec<String>,
}

impl Widget<Msg> for Label {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style("class:dialog");
        buf.fill(area, style);
        for (row, line) in self.lines.iter().take(usize::from(area.height)).enumerate() {
            buf.set_string(area.x, area.y + row as u16, line, style);
        }
    }

    fn dimension(&self, axis: Axis, _: u16, _: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => {
                let w = self.lines.iter().map(|l| str_width(l)).max().unwrap_or(0);
                Dimension::fixed(w as u16)
            }
            Axis::Vertical => Dimension::fixed(self.lines.len() as u16),
        }
    }
}

/// A push button: Enter/Space presses it, Left/Right move between buttons.
struct Button {
    label: &'static str,
}

impl Button {
    fn text(&self) -> String {
        format!(" [ {} ] ", self.label)
    }
}

impl Widget<Msg> for Button {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style(if ctx.is_focused() {
            "class:button.focused"
        } else {
            "class:button"
        });
        buf.fill(area, style);
        buf.set_string(area.x, area.y, &self.text(), style);
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, Msg>) -> EventResult {
        match event {
            InputEvent::Key(k) => match k.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    ctx.emit(format!("button {} pressed", self.label));
                    ctx.close_enclosing_float();
                }
                KeyCode::Left => ctx.focus_prev(),
                KeyCode::Right => ctx.focus_next(),
                _ => return EventResult::Ignored,
            },
            InputEvent::Mouse(m) if matches!(m.kind, MouseKind::Up(_)) => {
                ctx.emit(format!("button {} clicked", self.label));
                ctx.close_enclosing_float();
            }
            // Handle the press so that the release comes back to this button.
            InputEvent::Mouse(m) if matches!(m.kind, MouseKind::Down(_)) => {}
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn dimension(&self, axis: Axis, _: u16, _: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => Dimension::fixed(str_width(&self.text()) as u16),
            Axis::Vertical => Dimension::fixed(1),
        }
    }
}

/// The bottom line.
struct StatusBar {
    text: String,
}

impl Widget<Msg> for StatusBar {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style("class:status");
        buf.fill(area, style);
        let clipped: String = self.text.chars().take(usize::from(area.width)).collect();
        buf.set_string(area.x, area.y, &clipped, style);
    }
}

/// The popup anchored at the cursor: a few static items.
struct Popup;

const POPUP_ITEMS: [&str; 4] = [" alpha   ", " beta    ", " gamma   ", " delta   "];

impl Widget<Msg> for Popup {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style("class:popup");
        buf.fill(area, style);
        for (row, item) in POPUP_ITEMS
            .iter()
            .take(usize::from(area.height))
            .enumerate()
        {
            buf.set_string(area.x, area.y + row as u16, item, style);
        }
    }

    // The popup has the first refusal on keys: Esc closes it, everything else falls through to
    // the pane underneath (so you can keep moving the cursor and the popup follows).
    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, Msg>) -> EventResult {
        match event {
            InputEvent::Key(k) if k.code == KeyCode::Esc => {
                ctx.close_enclosing_float();
                EventResult::Handled
            }
            _ => EventResult::Ignored,
        }
    }

    fn dimension(&self, axis: Axis, _: u16, _: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => Dimension::fixed(9),
            Axis::Vertical => Dimension::fixed(POPUP_ITEMS.len() as u16),
        }
    }
}

fn stylesheet() -> Stylesheet {
    Stylesheet::from_rules([
        ("", "#cdd6f4 bg:#1e1e2e"),
        ("frame", "#6c7086"),
        ("frame.focused", "#89b4fa bold"),
        ("pane", "#cdd6f4 bg:#1e1e2e"),
        ("status", "#1e1e2e bg:#89b4fa"),
        ("dialog", "#ffffff bg:#585b70"),
        ("button", "#ffffff bg:#585b70"),
        ("button.focused", "#1e1e2e bg:#f9e2af bold"),
        ("popup", "#1e1e2e bg:#a6e3a1"),
    ])
    .expect("the stylesheet is valid")
}

const LEFT_TEXT: &[&str] = &[
    "Left pane",
    "",
    "Tab / Shift+Tab or a click move",
    "the focus to the other pane.",
    "Arrow keys move the cursor.",
    "Drag with the mouse to move it.",
];

const RIGHT_TEXT: &[&str] = &[
    "Right pane",
    "",
    "f   open the modal dialog",
    "p   toggle the popup at the cursor",
    "q   quit (Ctrl+C works too)",
];

fn build_ui() -> Ui<Msg> {
    let mut ui = Ui::new();
    ui.set_stylesheet(stylesheet());

    let left = ui.add(Pane {
        name: "left",
        lines: LEFT_TEXT,
        cursor: (0, 0),
    });
    let right = ui.add(Pane {
        name: "right",
        lines: RIGHT_TEXT,
        cursor: (0, 0),
    });
    let left_frame = ui.add(Frame {
        title: "Left",
        child: [left],
        closable: false,
    });
    let right_frame = ui.add(Frame {
        title: "Right",
        child: [right],
        closable: false,
    });
    let panes = ui.add(
        VSplit::new()
            .child(left_frame, Dimension::weighted(1))
            .child(right_frame, Dimension::weighted(1)),
    );
    let status = ui.add(StatusBar {
        text: " Tab: switch pane | f: dialog | p: popup | q: quit".to_owned(),
    });
    let root = ui.add(
        HSplit::new()
            .child(panes, Dimension::fill())
            .child(status, Dimension::fixed(1)),
    );
    ui.set_root(root);

    // The dialog: a frame around a message and a row of two buttons. It is built once and opened
    // and closed as a float.
    let message = ui.add(Label {
        lines: vec![
            "  This dialog is modal.".to_owned(),
            "  Tab and Shift+Tab cycle the buttons;".to_owned(),
            "  clicks outside it do nothing.".to_owned(),
            "  Esc or f closes it.".to_owned(),
        ],
    });
    let ok = ui.add(Button { label: "OK" });
    let cancel = ui.add(Button { label: "Cancel" });
    let buttons = ui.add(VSplit::new().auto(ok).auto(cancel));
    let body = ui.add(HSplit::new().auto(message).auto(buttons));
    let dialog = ui.add(Frame {
        title: "Dialog",
        child: [body],
        closable: true,
    });

    let popup = ui.add(Popup);

    ui.set_message_handler(move |text, ui| {
        if let Some(bar) = ui.get_mut::<StatusBar>(status) {
            bar.text = format!(" {text}");
        }
    });
    ui.set_fallback(move |event, ui| {
        let InputEvent::Key(key) = event else {
            return EventResult::Ignored;
        };
        match key.code {
            KeyCode::Char('q') if key.mods.is_empty() => ui.quit(),
            KeyCode::Char('c') if *key == Key::ctrl(KeyCode::Char('c')) => ui.quit(),
            KeyCode::Char('f') if key.mods.is_empty() => {
                ui.open_float(dialog, FloatOptions::dialog());
            }
            KeyCode::Char('p') if key.mods.is_empty() => {
                if !ui.close_float(popup) {
                    ui.open_float(popup, FloatOptions::popup(Placement::Cursor));
                }
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    });
    ui
}

fn main() -> io::Result<()> {
    let mut ui = build_ui();
    let mut terminal = Terminal::new()?;
    terminal.set_title("igel panes")?;
    let mut event_loop = EventLoop::new(terminal)?;
    event_loop.spawn_input(CrosstermSource);
    let result = event_loop.run(&mut ui);
    // Restore the terminal before returning (the input thread stays blocked in a read).
    let mut terminal = event_loop.into_backend();
    terminal.leave();
    result
}
