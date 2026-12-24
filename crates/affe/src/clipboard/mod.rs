//! The system clipboard (`149165e:src/clipboards/*.py`, Requirement 37).
//!
//! [`SystemClipboard`] is the Python `WrapperClipboard`: the backend is chosen once at startup
//! ([`select_backend`], from the platform and `XDG_SESSION_TYPE`) and every operation that fails
//! (missing executable, non-zero exit, I/O error, output that is not UTF-8) falls back to the
//! base64 [`FileClipboard`], so copied text is not lost on a headless machine.
//!
//! | platform / session  | write                                              | read                           |
//! |---------------------|----------------------------------------------------|--------------------------------|
//! | Linux, `wayland`    | `wl-copy`, then `wl-copy --primary` (stdin)        | `wl-paste --no-newline`        |
//! | Linux, `x11`/`xorg` | `xclip -selection primary`, then `... clipboard`   | `xclip -selection clipboard -o`|
//! | macOS               | `pbcopy` (stdin)                                   | `pbpaste`                      |
//! | anything else       | file                                               | file                           |
//!
//! Commands run through a [`CommandRunner`] (no shell, stderr discarded, stdout discarded when
//! writing) so tests can check the exact commands without starting any tool. Text read back has
//! `\r\n` normalized to `\n`. Python's selection type is always "characters", so the
//! [`ClipboardProvider`] of igel (plain text) carries everything the editor needs.
//!
//! [`SharedClipboard`] is the clonable handle the editor and the toolbars' line inputs share.
//!
//! The startup check for the clipboard tools is in [`check`].

mod base64;
pub mod check;
pub mod file;
pub mod macos;
#[cfg(test)]
mod tests;
pub mod wayland;
pub mod x11;

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::rc::Rc;

use igel::widgets::ClipboardProvider;

pub use file::FileClipboard;

/// The operating system, as far as the clipboard cares (Python's `sys.platform`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    MacOs,
    Other,
}

impl Platform {
    /// The platform this binary was built for.
    pub fn current() -> Platform {
        if cfg!(target_os = "linux") {
            Platform::Linux
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Other
        }
    }
}

/// Which mechanism the clipboard uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardBackend {
    Wayland,
    X11,
    MacOs,
    File,
}

/// Chooses the backend once at startup (`WrapperClipboard`): Linux with `XDG_SESSION_TYPE`
/// `wayland` or `x11`/`xorg`, or macOS; the file clipboard for anything else.
pub fn select_backend(platform: Platform, session_type: Option<&str>) -> ClipboardBackend {
    match (platform, session_type) {
        (Platform::Linux, Some("wayland")) => ClipboardBackend::Wayland,
        (Platform::Linux, Some("x11" | "xorg")) => ClipboardBackend::X11,
        (Platform::MacOs, _) => ClipboardBackend::MacOs,
        _ => ClipboardBackend::File,
    }
}

/// Runs the external clipboard commands. No shell is involved and stderr is discarded.
pub trait CommandRunner {
    /// Runs `program` with `args`, feeds `input` to its stdin, discards its stdout, and waits for
    /// it. A non-zero exit status is an error.
    fn write(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<()>;

    /// Runs `program` with `args` and an empty stdin and returns its stdout. A non-zero exit
    /// status is an error.
    fn read(&self, program: &str, args: &[&str]) -> io::Result<Vec<u8>>;
}

/// The [`CommandRunner`] that starts real processes with [`std::process::Command`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRunner;

fn check_status(program: &str, status: std::process::ExitStatus) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{program} failed: {status}")))
    }
}

impl CommandRunner for SystemRunner {
    fn write(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<()> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // Dropping the pipe closes the child's stdin. A child that exits without reading
        // everything makes the write fail with a broken pipe (Rust ignores SIGPIPE).
        let written = child.stdin.take().map(|mut stdin| stdin.write_all(input));
        let status = child.wait()?;
        check_status(program, status)?;
        written.transpose().map(|_| ())
    }

    fn read(&self, program: &str, args: &[&str]) -> io::Result<Vec<u8>> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut output = Vec::new();
        let read = child
            .stdout
            .take()
            .map(|mut out| out.read_to_end(&mut output));
        let status = child.wait()?;
        check_status(program, status)?;
        read.transpose()?;
        Ok(output)
    }
}

/// Decodes the stdout of a clipboard tool; text that is not UTF-8 is an error (which makes the
/// wrapper fall back to the file, as `bytes.decode('utf-8')` raising does in Python).
fn decode_output(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// The wrapper clipboard: the selected backend with the file clipboard as the fallback.
pub struct SystemClipboard {
    backend: ClipboardBackend,
    runner: Box<dyn CommandRunner>,
    file: FileClipboard,
}

impl SystemClipboard {
    /// A clipboard with an explicit backend, command runner and fallback file.
    pub fn new(
        backend: ClipboardBackend,
        runner: Box<dyn CommandRunner>,
        file: FileClipboard,
    ) -> SystemClipboard {
        SystemClipboard {
            backend,
            runner,
            file,
        }
    }

    /// The clipboard for this process: backend from the platform and `XDG_SESSION_TYPE`, real
    /// processes, the file `$TMPDIR/affe_clipboard_<user>`.
    pub fn detect() -> SystemClipboard {
        let session = std::env::var("XDG_SESSION_TYPE").ok();
        SystemClipboard::new(
            select_backend(Platform::current(), session.as_deref()),
            Box::new(SystemRunner),
            FileClipboard::from_env(),
        )
    }

    /// The backend in use (the fallback is not reflected here).
    #[cfg(test)]
    pub fn backend(&self) -> ClipboardBackend {
        self.backend
    }

    fn backend_write(&self, text: &str) -> io::Result<()> {
        match self.backend {
            ClipboardBackend::Wayland => wayland::write(&*self.runner, text),
            ClipboardBackend::X11 => x11::write(&*self.runner, text),
            ClipboardBackend::MacOs => macos::write(&*self.runner, text),
            ClipboardBackend::File => Err(io::Error::other("no system clipboard")),
        }
    }

    fn backend_read(&self) -> io::Result<String> {
        match self.backend {
            ClipboardBackend::Wayland => wayland::read(&*self.runner),
            ClipboardBackend::X11 => x11::read(&*self.runner),
            ClipboardBackend::MacOs => macos::read(&*self.runner),
            ClipboardBackend::File => Err(io::Error::other("no system clipboard")),
        }
    }
}

impl ClipboardProvider for SystemClipboard {
    /// Writes through the backend; if that fails, to the file. Failing to write the file as well
    /// is ignored: a clipboard error must not take the editor down.
    fn set_text(&mut self, text: &str) {
        if self.backend_write(text).is_err() {
            let _ = self.file.write(text);
        }
    }

    /// Reads through the backend; if that fails, from the file. `None` only if the file exists
    /// but cannot be read or decoded. `\r\n` becomes `\n`.
    fn text(&mut self) -> Option<String> {
        let text = self.backend_read().or_else(|_| self.file.read()).ok()?;
        Some(text.replace("\r\n", "\n"))
    }
}

/// A clonable handle to one clipboard, shared by the editor and the text inputs (single-threaded,
/// like the whole UI).
#[derive(Clone)]
pub struct SharedClipboard(Rc<RefCell<dyn ClipboardProvider>>);

impl SharedClipboard {
    /// Shares `clipboard`.
    pub fn new(clipboard: impl ClipboardProvider + 'static) -> SharedClipboard {
        SharedClipboard(Rc::new(RefCell::new(clipboard)))
    }
}

impl ClipboardProvider for SharedClipboard {
    fn set_text(&mut self, text: &str) {
        self.0.borrow_mut().set_text(text);
    }

    fn text(&mut self) -> Option<String> {
        self.0.borrow_mut().text()
    }
}
