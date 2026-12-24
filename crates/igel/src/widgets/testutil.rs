//! Test harness for the widget tests: a `Ui`, a [`TestBackend`] and helpers that feed events and
//! produce the text + compact style dump used by the `insta` snapshots.

use std::time::{Duration, Instant};

use crate::buffer::Buffer;
use crate::event::Event;
use crate::key::{Key, KeyCode, Modifiers};
use crate::mouse::{MouseButton, MouseEvent, MouseKind, WheelDirection};
use crate::style::{Color, Style};
use crate::terminal::Backend;
use crate::testing::TestBackend;
use crate::ui::Ui;
use crate::widgets::default_stylesheet;

pub struct Harness<M: 'static> {
    pub ui: Ui<M>,
    pub tb: TestBackend,
    pub messages: Vec<M>,
    clock: Instant,
}

impl<M: 'static> Harness<M> {
    /// A harness of the given size with the default stylesheet.
    pub fn new(width: u16, height: u16) -> Harness<M> {
        let mut ui = Ui::new();
        ui.set_stylesheet(default_stylesheet());
        Harness {
            ui,
            tb: TestBackend::new(width, height),
            messages: Vec::new(),
            clock: Instant::now(),
        }
    }

    /// Renders the `Ui` and shows it on the virtual terminal.
    pub fn draw(&mut self) {
        let (w, h) = self.tb.size().unwrap();
        let mut buf = Buffer::new(w, h);
        let cursor = self.ui.render(&mut buf);
        self.tb.draw(&buf, cursor).unwrap();
        // Messages produced while rendering (focus hooks run before the frame is drawn).
        self.messages.extend(self.ui.take_messages());
    }

    fn send(&mut self, event: Event<()>) {
        self.ui.dispatch(event);
        self.messages.extend(self.ui.take_messages());
        self.draw();
    }

    pub fn key(&mut self, key: Key) {
        self.send(Event::Key(key));
    }

    pub fn press(&mut self, code: KeyCode) {
        self.key(Key::plain(code));
    }

    pub fn ctrl(&mut self, c: char) {
        self.key(Key::ctrl(KeyCode::Char(c)));
    }

    /// Types each character of `text`.
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::char(c));
        }
    }

    pub fn paste(&mut self, text: &str) {
        self.send(Event::Paste(text.to_owned()));
    }

    pub fn resize(&mut self, w: u16, h: u16) {
        self.tb.resize(w, h);
        self.send(Event::Resize(w, h));
    }

    fn mouse(&mut self, kind: MouseKind, x: u16, y: u16, gap_ms: u64) {
        self.clock += Duration::from_millis(gap_ms);
        self.send(Event::Mouse(MouseEvent {
            kind,
            x,
            y,
            mods: Modifiers::NONE,
            time: self.clock,
        }));
    }

    pub fn mouse_down(&mut self, x: u16, y: u16) {
        self.mouse(MouseKind::Down(MouseButton::Left), x, y, 1);
    }

    pub fn mouse_up(&mut self, x: u16, y: u16) {
        self.mouse(MouseKind::Up(MouseButton::Left), x, y, 1);
    }

    pub fn mouse_drag(&mut self, x: u16, y: u16) {
        self.mouse(MouseKind::Drag(MouseButton::Left), x, y, 1);
    }

    /// Press and release at the same cell, 1 ms apart.
    pub fn click(&mut self, x: u16, y: u16) {
        self.mouse_down(x, y);
        self.mouse_up(x, y);
    }

    /// A second click `ms` milliseconds after the previous event.
    pub fn click_after(&mut self, x: u16, y: u16, ms: u64) {
        self.clock += Duration::from_millis(ms);
        self.click(x, y);
    }

    pub fn wheel(&mut self, x: u16, y: u16, direction: WheelDirection, count: u32) {
        self.mouse(MouseKind::Wheel { direction, count }, x, y, 1);
    }

    /// The text rows of the virtual terminal.
    pub fn lines(&self) -> Vec<String> {
        self.tb.lines()
    }

    /// The text rows joined with newlines, with trailing empty rows dropped.
    pub fn text(&self) -> String {
        let mut lines = self.lines();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// The text plus a compact style dump: a grid of style letters (`.` is the default style)
    /// and a legend of the distinct styles in order of first appearance.
    pub fn snapshot(&self) -> String {
        let (w, h) = self.tb.size().unwrap();
        let mut legend: Vec<Style> = Vec::new();
        let mut grid = Vec::new();
        for y in 0..h {
            let mut row = String::new();
            for x in 0..w {
                let style = self.tb.style_at(x, y);
                if style == Style::new() {
                    row.push('.');
                    continue;
                }
                let i = legend.iter().position(|s| *s == style).unwrap_or_else(|| {
                    legend.push(style);
                    legend.len() - 1
                });
                row.push(char::from(b'a' + i as u8));
            }
            grid.push(row.trim_end_matches('.').to_owned());
        }
        while grid.last().is_some_and(String::is_empty) {
            grid.pop();
        }
        let mut out = String::new();
        out.push_str("--- text ---\n");
        for line in self.lines() {
            out.push('|');
            out.push_str(&line);
            out.push('\n');
        }
        out.push_str("--- styles ---\n");
        for row in &grid {
            out.push('|');
            out.push_str(row);
            out.push('\n');
        }
        for (i, style) in legend.iter().enumerate() {
            out.push_str(&format!(
                "{} = {}\n",
                char::from(b'a' + i as u8),
                describe(*style)
            ));
        }
        if let Some((x, y)) = self.tb.cursor() {
            out.push_str(&format!("cursor = {x},{y}\n"));
        }
        out
    }
}

fn color(c: Color) -> String {
    match c {
        Color::Default => "default".to_owned(),
        Color::Indexed(i) => format!("ansi{i}"),
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
    }
}

/// A style as `fg on bg bold underline ...`.
pub fn describe(style: Style) -> String {
    let mut parts = Vec::new();
    if let Some(fg) = style.fg {
        parts.push(color(fg));
    }
    if let Some(bg) = style.bg {
        parts.push(format!("on {}", color(bg)));
    }
    for (flag, name) in [
        (style.bold, "bold"),
        (style.italic, "italic"),
        (style.reverse, "reverse"),
        (style.underline, "underline"),
    ] {
        if flag == Some(true) {
            parts.push(name.to_owned());
        }
    }
    if parts.is_empty() {
        "plain".to_owned()
    } else {
        parts.join(" ")
    }
}

/// A [`LayoutQuery`](crate::widget::LayoutQuery) for widgets that have no children.
pub struct NoQuery;

impl crate::widget::LayoutQuery for NoQuery {
    fn is_visible(&self, _id: crate::widget::WidgetId) -> bool {
        false
    }

    fn dimension(
        &self,
        _id: crate::widget::WidgetId,
        _axis: crate::layout::Axis,
        _cross: u16,
    ) -> crate::layout::Dimension {
        crate::layout::Dimension::zero()
    }
}
