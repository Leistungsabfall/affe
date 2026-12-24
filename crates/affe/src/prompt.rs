//! The read-only confirmation shown before the editor starts (`wait_for_enter_or_ctrl_c`).

use std::io::{self, Write};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

/// What the user answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Enter: continue in read-only mode.
    Continue,
    /// Ctrl+C (or the input ended): quit with status 0, like the Python handler.
    Quit,
}

/// Waits for Enter or Ctrl+C.
///
/// On a terminal the keys are read in raw mode, so Ctrl+C arrives as a key instead of killing the
/// process with SIGINT (Python's handler exits with status 0). Without a terminal (piped input) a
/// line is read instead; end of input counts as Ctrl+C.
pub fn wait_for_enter_or_ctrl_c() -> Answer {
    let answer = if enable_raw_mode().is_ok() {
        let answer = read_keys();
        let _ = disable_raw_mode();
        answer
    } else {
        let mut line = String::new();
        match io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => Answer::Quit,
            Ok(_) => Answer::Continue,
        }
    };
    // Raw mode does not echo Enter: finish the prompt line.
    println!();
    let _ = io::stdout().flush();
    answer
}

fn read_keys() -> Answer {
    loop {
        match event::read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Enter => return Answer::Continue,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Answer::Quit;
                }
                _ => {}
            },
            Ok(_) => {}
            Err(_) => return Answer::Quit,
        }
    }
}
