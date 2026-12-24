//! Shows normalized events live: keys, mouse (with double-click detection), wheel counts, paste and
//! resize.
//!
//! Run with `cargo run -p igel --example keylog`; press Ctrl+C to quit.
//!
//! The program is event driven: it sleeps in the kernel while nothing happens (~0 % CPU), draws one
//! frame per burst of events, and merges consecutive wheel events into one line with a count.

use std::io;

use igel::style::{Color, Style};
use igel::{
    App, Buffer, CrosstermSource, DoubleClickDetector, Event, EventLoop, Key, KeyCode, MouseEvent,
    MouseKind, Rect, Terminal,
};

const MAX_LOG: usize = 500;

struct KeyLog {
    lines: Vec<String>,
    events: u64,
    clicks: DoubleClickDetector,
    quit: bool,
}

impl KeyLog {
    fn push(&mut self, line: String) {
        self.events += 1;
        self.lines.push(line);
        if self.lines.len() > MAX_LOG {
            self.lines.remove(0);
        }
    }

    fn describe_mouse(&mut self, m: &MouseEvent) -> String {
        let double = self.clicks.observe(m);
        let what = match m.kind {
            MouseKind::Down(b) => format!("down {b:?}"),
            MouseKind::Up(b) if double => format!("up {b:?} (double click)"),
            MouseKind::Up(b) => format!("up {b:?}"),
            MouseKind::Drag(b) => format!("drag {b:?}"),
            MouseKind::Moved => "moved".to_string(),
            MouseKind::Wheel { direction, count } => format!("wheel {direction:?} x{count}"),
        };
        let mods = if m.mods.is_empty() {
            String::new()
        } else {
            format!(" {:?}", m.mods)
        };
        format!("mouse  {what} at {},{}{mods}", m.x, m.y)
    }
}

impl App for KeyLog {
    type User = ();

    fn handle_event(&mut self, event: Event<()>) -> bool {
        match event {
            Event::Key(key) => {
                let detail = format!("{key:?}");
                self.push(format!("key    {key:<18} {detail}"));
                if key == Key::ctrl(KeyCode::Char('c')) {
                    self.quit = true;
                }
            }
            Event::Mouse(m) => {
                let line = self.describe_mouse(&m);
                self.push(line);
            }
            Event::Paste(text) => {
                let mut shown: String =
                    text.chars().take(40).flat_map(char::escape_debug).collect();
                if text.chars().count() > 40 {
                    shown.push('…');
                }
                self.push(format!(
                    "paste  {} chars: \"{shown}\"",
                    text.chars().count()
                ));
            }
            Event::Resize(w, h) => {
                self.push(format!("resize {w}x{h}"));
            }
            Event::User(()) => {}
        }
        true
    }

    fn render(&mut self, buf: &mut Buffer) -> Option<(u16, u16)> {
        let (w, h) = (buf.width(), buf.height());
        let header = Style::new()
            .with_fg(Color::Rgb(0x1e, 0x1e, 0x2e))
            .with_bg(Color::Rgb(0x89, 0xb4, 0xfa))
            .with_bold(true);
        let body = Style::new().with_fg(Color::Rgb(0xcd, 0xd6, 0xf4));
        let dim = Style::new().with_fg(Color::Rgb(0x7f, 0x84, 0x9c));

        if h == 0 {
            return None;
        }
        buf.fill(Rect::new(0, 0, w, 1), header);
        buf.set_string(
            0,
            0,
            &format!(
                " keylog: {} events, {}x{} — press keys, click, scroll, paste; Ctrl+C quits",
                self.events, w, h
            ),
            header,
        );
        let rows = usize::from(h.saturating_sub(1));
        let skip = self.lines.len().saturating_sub(rows);
        for (i, line) in self.lines[skip..].iter().enumerate() {
            let style = if i + 1 == self.lines.len() - skip {
                body.merge(Style::new().with_bold(true))
            } else {
                dim
            };
            buf.set_string(0, 1 + i as u16, line, style);
        }
        None
    }

    fn should_quit(&self) -> bool {
        self.quit
    }
}

fn main() -> io::Result<()> {
    let mut terminal = Terminal::new()?;
    terminal.set_title("igel keylog")?;
    let mut event_loop = EventLoop::new(terminal)?;
    event_loop.spawn_input(CrosstermSource);

    let mut app = KeyLog {
        lines: Vec::new(),
        events: 0,
        clicks: DoubleClickDetector::new(),
        quit: false,
    };
    let result = event_loop.run(&mut app);
    // Restore the terminal before returning (and before the process exits with the input thread
    // still blocked in a read).
    let mut terminal = event_loop.into_backend();
    terminal.leave();
    result
}
