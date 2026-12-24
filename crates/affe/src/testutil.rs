//! Test harness: drives any igel [`App`] (a `Ui`, or the whole `crate::app::AffeApp`) on a
//! [`TestBackend`] and dumps the screen as text plus a compact style grid for `insta` snapshots.

use igel::style::Color;
use igel::terminal::Backend;
use igel::{App, Buffer, Event, Key, KeyCode, Style, TestBackend};

pub struct Harness<A: App> {
    pub app: A,
    pub tb: TestBackend,
}

impl<A: App> Harness<A> {
    pub fn new(app: A, width: u16, height: u16) -> Harness<A> {
        let mut h = Harness {
            app,
            tb: TestBackend::new(width, height),
        };
        h.draw();
        h
    }

    /// Renders the app and shows it on the virtual terminal.
    pub fn draw(&mut self) {
        let (w, h) = self.tb.size().unwrap();
        let mut buf = Buffer::new(w, h);
        let cursor = self.app.render(&mut buf);
        self.tb.draw(&buf, cursor).unwrap();
    }

    pub fn send(&mut self, event: Event<A::User>) {
        self.app.handle_event(event);
        self.draw();
    }

    pub fn key(&mut self, key: Key) {
        self.send(Event::Key(key));
    }

    pub fn press(&mut self, code: KeyCode) {
        self.key(Key::plain(code));
    }

    pub fn press_n(&mut self, code: KeyCode, n: usize) {
        for _ in 0..n {
            self.press(code);
        }
    }

    pub fn ctrl(&mut self, c: char) {
        self.key(Key::ctrl(KeyCode::Char(c)));
    }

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

    pub fn lines(&self) -> Vec<String> {
        self.tb.lines()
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
            grid.push(row);
        }
        let mut out = String::from("--- text ---\n");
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
        match self.tb.cursor() {
            Some((x, y)) => out.push_str(&format!("cursor = {x},{y}\n")),
            None => out.push_str("cursor = hidden\n"),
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

/// A style as `fg on bg bold reverse ...`.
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
