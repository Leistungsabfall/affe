//! Idle CPU use (Requirement 8.3: approximately 0% CPU while no input, timer or background event
//! is pending). Runs the real binary on a pseudo-terminal, waits until its start-up work (the
//! highlighter's catch-up on the whole file) is over, and measures the CPU time of the process
//! over an idle window. `scripts/idle_cpu.sh` does the same from a shell.
//!
//! * Release builds: the 100 000-line file, a 5 s settle time, a 5 s window, at most 1% CPU.
//! * Debug builds: a 2 000-line file (the unoptimised highlighter would take minutes for 100 000
//!   lines), a 3 s settle time and window, at most 10% CPU.
//! * `AFFE_IDLE_THRESHOLD_PCT` overrides the threshold.
//!
//! The CPU time comes from `/proc/<pid>/stat` on Linux and `ps` on macOS. The test is skipped,
//! with a message, where there is no pseudo-terminal or the CPU time cannot be read.

#![cfg(unix)]

#[path = "../benches/common/mod.rs"]
mod common;
mod pty;

use std::process::Command;
use std::time::{Duration, Instant};

use common::{TempFile, gate_text};
use pty::Pty;

const RELEASE: bool = !cfg!(debug_assertions);

/// The CPU time (user + system) of `pid`, if it can be read.
fn cpu_time(pid: u32) -> Option<Duration> {
    if cfg!(target_os = "linux") {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The command name (field 2) is in parentheses and may hold spaces: count after it.
        let fields: Vec<&str> = stat.rsplit_once(") ")?.1.split(' ').collect();
        let ticks: u64 =
            fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?;
        // SAFETY: `sysconf` has no preconditions.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
        Some(Duration::from_secs_f64(ticks as f64 / hz as f64))
    } else {
        // `[[dd-]hh:]mm:ss.cc`
        let out = Command::new("ps")
            .args(["-o", "time=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        let text = text.trim();
        let (days, clock) = match text.split_once('-') {
            Some((d, rest)) => (d.parse::<f64>().ok()?, rest),
            None => (0.0, text),
        };
        let seconds = clock.split(':').try_fold(0.0, |acc, part| {
            Some(acc * 60.0 + part.parse::<f64>().ok()?)
        })?;
        Some(Duration::from_secs_f64(days * 86_400.0 + seconds))
    }
}

#[test]
fn an_idle_editor_uses_no_cpu() {
    let (lines, settle, window, default_threshold) = if RELEASE {
        (100_000, 5, 5, 1.0)
    } else {
        (2_000, 3, 3, 10.0)
    };
    let threshold = std::env::var("AFFE_IDLE_THRESHOLD_PCT")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(default_threshold);
    let file = TempFile::new("idle.py", &gate_text(lines));
    let pty = match Pty::open(200, 60) {
        Ok(pty) => pty,
        Err(error) => {
            eprintln!("skipped: no pseudo-terminal can be allocated here ({error})");
            return;
        }
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_affe"));
    command
        .arg(&file.path)
        .current_dir(file.dir())
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("AFFE_HEADLESS", "1");
    let mut running = pty.spawn(&mut command).expect("the binary starts");
    let pid = running.child.id();

    std::thread::sleep(Duration::from_secs(settle));
    let measured = (|| {
        if running.child.try_wait().ok()?.is_some() {
            panic!("the editor exited by itself");
        }
        let cpu0 = cpu_time(pid)?;
        let t0 = Instant::now();
        std::thread::sleep(Duration::from_secs(window));
        let cpu1 = cpu_time(pid)?;
        Some((cpu1.saturating_sub(cpu0), t0.elapsed()))
    })();

    let _ = running.child.kill();
    let _ = running.finish();

    let Some((cpu, wall)) = measured else {
        eprintln!("skipped: the CPU time of the process cannot be read here");
        return;
    };
    let percent = 100.0 * cpu.as_secs_f64() / wall.as_secs_f64();
    println!(
        "idle CPU, {lines} lines: {:.3} s of CPU in {:.2} s = {percent:.3}% of one core (threshold {threshold}%)",
        cpu.as_secs_f64(),
        wall.as_secs_f64()
    );
    assert!(
        percent <= threshold,
        "idle CPU use {percent:.3}% exceeds {threshold}%"
    );
}
