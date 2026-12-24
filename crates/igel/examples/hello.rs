//! A styled box that redraws correctly on resize and exits on `q`.
//!
//! Run with `cargo run -p igel --example hello`.
//!
//! This is a throwaway demo: it reads crossterm events directly (the real event loop comes later).

use std::io;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use igel::style::{Color, Style};
use igel::{Backend, Buffer, Rect, Terminal};

fn draw_frame(buf: &mut Buffer) {
    let (w, h) = (buf.width(), buf.height());
    let background = Style::new().with_bg(Color::Rgb(0x1e, 0x1e, 0x2e));
    let border = Style::new()
        .with_fg(Color::Rgb(0x89, 0xb4, 0xfa))
        .with_bg(Color::Rgb(0x1e, 0x1e, 0x2e));
    let title = border.merge(Style::new().with_bold(true));
    let body = Style::new()
        .with_fg(Color::Rgb(0xcd, 0xd6, 0xf4))
        .with_bg(Color::Rgb(0x1e, 0x1e, 0x2e));
    let accent = body.merge(
        Style::new()
            .with_fg(Color::Rgb(0xf3, 0x8b, 0xa8))
            .with_italic(true),
    );

    buf.fill(buf.area(), Style::new());
    if w < 24 || h < 7 {
        buf.set_string(0, 0, "terminal too small", Style::new().with_bold(true));
        return;
    }

    // Centered box, 40 columns by 9 rows at most.
    let (bw, bh) = (w.min(40), h.min(9));
    let (bx, by) = ((w - bw) / 2, (h - bh) / 2);
    buf.fill(Rect::new(bx, by, bw, bh), background);

    let hline = "─".repeat(usize::from(bw) - 2);
    buf.set_string(bx, by, &format!("╭{hline}╮"), border);
    buf.set_string(bx, by + bh - 1, &format!("╰{hline}╯"), border);
    for y in by + 1..by + bh - 1 {
        buf.set_string(bx, y, "│", border);
        buf.set_string(bx + bw - 1, y, "│", border);
    }

    let center = |buf: &mut Buffer, row: u16, text: &str, style: Style| {
        let width = igel::str_width(text) as u16;
        let x = bx + 1 + (bw - 2).saturating_sub(width) / 2;
        buf.set_string(x, by + row, text, style);
    };
    center(buf, 1, " igel ", title);
    center(buf, 3, "Hello, wörld! 世界 😀", body);
    center(buf, 4, &format!("{w}×{h} cells"), accent);
    center(buf, 6, "press q to quit", body);
}

fn main() -> io::Result<()> {
    let mut terminal = Terminal::new()?;
    terminal.set_title("igel hello")?;
    loop {
        let (w, h) = terminal.size()?;
        let mut buf = Buffer::new(w, h);
        draw_frame(&mut buf);
        terminal.draw(&buf, None)?;

        // Blocks until something happens: no idle work between events.
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Char('q') => break,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                _ => {}
            },
            // A resize changes the size seen at the top of the loop; the renderer notices the new
            // buffer size and redraws everything.
            Event::Resize(..) => terminal.invalidate(),
            _ => {}
        }
    }
    Ok(())
}
