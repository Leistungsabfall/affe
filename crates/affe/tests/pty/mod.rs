//! A minimal pseudo-terminal for the tests that run the real binary (`tests/startup.rs`,
//! `tests/idle_cpu.rs`): `openpty`, the child with the slave as its controlling terminal and
//! as stdin/stdout/stderr, and a reader thread that drains the master and timestamps the output.

#![allow(dead_code)]
#![cfg(unix)]

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// A pseudo-terminal pair.
pub struct Pty {
    master: OwnedFd,
    slave: OwnedFd,
}

impl Pty {
    /// Allocates a pseudo-terminal of `cols` x `rows`, or fails (no `/dev/ptmx`, a sandbox...).
    pub fn open(cols: u16, rows: u16) -> io::Result<Pty> {
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: both out-pointers are valid; the name and termios pointers may be null.
        let result = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &size as *const libc::winsize as *mut libc::winsize,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `openpty` returned two new descriptors that nothing else owns.
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        Ok(Pty { master, slave })
    }

    /// Starts `command` with the slave as its terminal. The parent's copy of the slave is closed,
    /// so the reader sees the end of the output when the child (and anything that inherited the
    /// terminal) has exited.
    pub fn spawn(self, command: &mut Command) -> io::Result<Running> {
        let stdio = |slave: &OwnedFd| slave.try_clone().map(Stdio::from);
        command
            .stdin(stdio(&self.slave)?)
            .stdout(stdio(&self.slave)?)
            .stderr(stdio(&self.slave)?);
        // SAFETY: only async-signal-safe calls (`setsid`, `ioctl`) between fork and exec.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(io::Error::last_os_error());
                }
                // The slave is stdin: make it the controlling terminal of the new session.
                if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let start = Instant::now();
        let child = command.spawn()?;
        drop(self.slave);
        let master = File::from(self.master);
        let writer = master.try_clone()?;
        let (tx, output) = mpsc::channel();
        std::thread::spawn(move || drain(master, start, tx));
        Ok(Running {
            child,
            start,
            output,
            writer,
        })
    }
}

/// Everything the child wrote, with arrival times (since the spawn).
#[derive(Debug, Default)]
pub struct Output {
    pub bytes: Vec<u8>,
    pub first_byte: Option<Duration>,
    pub last_byte: Option<Duration>,
}

impl Output {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

fn drain(mut master: File, start: Instant, tx: mpsc::Sender<Output>) {
    let mut out = Output::default();
    let mut chunk = [0u8; 64 * 1024];
    // Reading the master ends with an error (EIO on Linux) or 0 bytes (macOS) once the slave is
    // closed everywhere.
    while let Ok(n) = master.read(&mut chunk) {
        if n == 0 {
            break;
        }
        let now = start.elapsed();
        out.first_byte.get_or_insert(now);
        out.last_byte = Some(now);
        out.bytes.extend_from_slice(&chunk[..n]);
    }
    let _ = tx.send(out);
}

/// A child running on a pseudo-terminal.
pub struct Running {
    pub child: Child,
    pub start: Instant,
    output: Receiver<Output>,
    /// The master side, kept open until the output is collected (a closed master hangs the child
    /// up). Writing to it sends input to the child.
    pub writer: File,
}

impl Running {
    /// Waits for the child to exit and collects its output. Returns the exit status, the time
    /// from the spawn to the exit, and the output.
    pub fn finish(mut self) -> io::Result<(std::process::ExitStatus, Duration, Output)> {
        let status = self.child.wait()?;
        let elapsed = self.start.elapsed();
        let output = self
            .output
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| io::Error::other("the output of the child did not end"))?;
        drop(self.writer);
        Ok((status, elapsed, output))
    }

    /// The raw descriptor of the master (for tests that need to size the window or the like).
    pub fn master_fd(&self) -> i32 {
        self.writer.as_raw_fd()
    }
}
