//! Startup timing (Requirement 8.1, 8.5): runs the real binary with the hidden
//! `--exit-after-first-frame` flag on a pseudo-terminal and measures the time from the spawn to
//! the exit, which comes right after the first frame has been written and flushed.
//!
//! The measured time includes the process start, reading the 100 000-line (about 7 MB) file,
//! building the buffer and the UI, entering full-screen mode and writing the 200x60 frame. The
//! documented target is 50 ms. The budget of the assertion (milliseconds, applied to the median
//! of [`RUNS`] runs):
//!
//! * `AFFE_STARTUP_BUDGET_MS` if set (CI uses 500 on shared runners);
//! * else 50 ms in a release build (`cargo test --release`), the target itself;
//! * else 500 ms in a debug build (an unoptimised binary).
//!
//! The tests are skipped, with a message, where no pseudo-terminal can be allocated.

#![cfg(unix)]

#[path = "../benches/common/mod.rs"]
mod common;
mod pty;

use std::process::Command;
use std::time::Duration;

use common::{LINES, TempFile, gate_text};
use igel::terminal::{ENTER_SEQUENCE, LEAVE_SEQUENCE};
use pty::{Output, Pty};

const RUNS: usize = 5;

fn budget() -> Duration {
    let ms = std::env::var("AFFE_STARTUP_BUDGET_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(if cfg!(debug_assertions) { 500 } else { 50 });
    Duration::from_millis(ms)
}

/// The text of the screen: the output without its escape sequences (CSI and OSC).
fn visible_text(bytes: &[u8]) -> String {
    let mut text = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != 0x1b {
            text.push(bytes[i]);
            i += 1;
            continue;
        }
        match bytes.get(i + 1) {
            // CSI: parameters, then a final byte 0x40..=0x7e.
            Some(b'[') => {
                i += 2;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                i += 1;
            }
            // OSC: up to BEL.
            Some(b']') => {
                while i < bytes.len() && bytes[i] != 7 {
                    i += 1;
                }
                i += 1;
            }
            _ => i += 2,
        }
    }
    String::from_utf8_lossy(&text).into_owned()
}

fn command(path: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_affe"));
    command
        .arg("--exit-after-first-frame")
        .arg(path)
        .current_dir(path.parent().expect("the file has a directory"))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("LANG", "en_US.UTF-8")
        .env("AFFE_HEADLESS", "1");
    command
}

/// One run: the exit time and the output, or `None` if there is no pseudo-terminal.
fn run_once(path: &std::path::Path) -> Option<(Duration, Output)> {
    let pty = match Pty::open(200, 60) {
        Ok(pty) => pty,
        Err(error) => {
            eprintln!("skipped: no pseudo-terminal can be allocated here ({error})");
            return None;
        }
    };
    let running = pty.spawn(&mut command(path)).expect("the binary starts");
    let (status, elapsed, output) = running.finish().expect("the binary exits");
    assert!(
        status.success(),
        "exit status {status:?}, output: {:?}",
        output.text()
    );
    Some((elapsed, output))
}

#[test]
fn exit_after_first_frame_draws_one_frame_and_restores_the_terminal() {
    let file = TempFile::new("small.py", "def hello():\n    return 42\n");
    let Some((_, output)) = run_once(&file.path) else {
        return;
    };
    let bytes = &output.bytes;
    let contains = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(
        contains(ENTER_SEQUENCE),
        "no alternate screen: {:?}",
        output.text()
    );
    // The first frame shows the file (before the highlighter's first reply).
    let screen = visible_text(bytes);
    assert!(screen.contains("hello():"), "no first frame: {screen:?}");
    assert!(screen.contains("return 42"), "{screen:?}");
    // The terminal is left the normal way, after the frame.
    assert!(
        contains(LEAVE_SEQUENCE),
        "the terminal was not restored: {:?}",
        output.text()
    );
    let enter = bytes
        .windows(ENTER_SEQUENCE.len())
        .position(|w| w == ENTER_SEQUENCE)
        .unwrap();
    let frame = bytes.windows(8).position(|w| w == b"hello():").unwrap();
    let leave = bytes
        .windows(LEAVE_SEQUENCE.len())
        .rposition(|w| w == LEAVE_SEQUENCE)
        .unwrap();
    assert!(enter < frame && frame < leave);
}

#[test]
fn time_to_first_frame_of_a_100k_line_file() {
    let text = gate_text(LINES);
    let file = TempFile::new("big.py", &text);
    let mut exits = Vec::new();
    let mut first_bytes = Vec::new();
    let mut last_bytes = Vec::new();
    // One run that is not measured: the file cache, the dynamic linker's cache.
    if run_once(&file.path).is_none() {
        return;
    }
    for _ in 0..RUNS {
        let (elapsed, output) = run_once(&file.path).expect("a pseudo-terminal");
        assert!(
            visible_text(&output.bytes).contains("self, "),
            "the first frame has no text"
        );
        exits.push(elapsed);
        first_bytes.push(output.first_byte.expect("output"));
        last_bytes.push(output.last_byte.expect("output"));
    }
    let (exits, first_bytes, last_bytes) = (
        common::Stats::new(exits),
        common::Stats::new(first_bytes),
        common::Stats::new(last_bytes),
    );
    let budget = budget();
    println!(
        "startup, {LINES} lines, {} bytes (target 50 ms, budget {} ms):\n  \
         spawn to exit:          {exits}\n  spawn to first byte:    {first_bytes}\n  \
         spawn to last byte:     {last_bytes}",
        text.len(),
        budget.as_millis()
    );
    assert!(
        exits.median() <= budget,
        "median time to the first frame {:?} exceeds {budget:?} ({exits})",
        exits.median()
    );
}
