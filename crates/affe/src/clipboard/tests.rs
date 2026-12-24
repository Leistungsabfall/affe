//! Backend selection and the exact commands of each backend, checked with a fake
//! [`CommandRunner`] (no clipboard tool is started). The Linux backends can only be verified this
//! way on a Mac.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use igel::widgets::{ClipboardProvider, MemoryClipboard};

use super::*;
use crate::file::testutil::TempDir;

/// One recorded command: program, arguments, and the stdin of a write (`None` for a read).
type Call = (String, Vec<String>, Option<Vec<u8>>);

/// Records every command and answers reads with `stdout`; fails the calls selected by `fail`.
#[derive(Clone, Default)]
struct FakeRunner {
    calls: Rc<RefCell<Vec<Call>>>,
    stdout: Rc<RefCell<Vec<u8>>>,
    /// Fails call number `n` (0-based) and every later one when set.
    fail_from: Rc<Cell<Option<usize>>>,
}

impl FakeRunner {
    fn answering(stdout: &[u8]) -> FakeRunner {
        let runner = FakeRunner::default();
        *runner.stdout.borrow_mut() = stdout.to_vec();
        runner
    }

    fn failing_from(n: usize) -> FakeRunner {
        let runner = FakeRunner::default();
        runner.fail_from.set(Some(n));
        runner
    }

    fn record(&self, program: &str, args: &[&str], input: Option<&[u8]>) -> io::Result<()> {
        let mut calls = self.calls.borrow_mut();
        let index = calls.len();
        calls.push((
            program.to_owned(),
            args.iter().map(|&a| a.to_owned()).collect(),
            input.map(<[u8]>::to_vec),
        ));
        match self.fail_from.get() {
            Some(n) if index >= n => Err(io::Error::from(io::ErrorKind::NotFound)),
            _ => Ok(()),
        }
    }

    /// The commands as `program arg arg` strings, with the stdin of writes appended after `<`.
    fn log(&self) -> Vec<String> {
        self.calls
            .borrow()
            .iter()
            .map(|(program, args, input)| {
                let mut line = std::iter::once(program.clone())
                    .chain(args.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(" ");
                if let Some(input) = input {
                    line.push_str(&format!(" < {:?}", String::from_utf8_lossy(input)));
                }
                line
            })
            .collect()
    }
}

impl CommandRunner for FakeRunner {
    fn write(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<()> {
        self.record(program, args, Some(input))
    }

    fn read(&self, program: &str, args: &[&str]) -> io::Result<Vec<u8>> {
        self.record(program, args, None)?;
        Ok(self.stdout.borrow().clone())
    }
}

fn clipboard(backend: ClipboardBackend, runner: &FakeRunner, dir: &TempDir) -> SystemClipboard {
    SystemClipboard::new(
        backend,
        Box::new(runner.clone()),
        FileClipboard::new(dir.path(), "tester"),
    )
}

// ---- backend selection -------------------------------------------------------------------------

#[test]
fn backend_selection_follows_platform_and_session_type() {
    use ClipboardBackend as B;
    use Platform as P;
    for (platform, session, expected) in [
        (P::Linux, Some("wayland"), B::Wayland),
        (P::Linux, Some("x11"), B::X11),
        (P::Linux, Some("xorg"), B::X11),
        (P::Linux, Some("tty"), B::File),
        (P::Linux, Some(""), B::File),
        (P::Linux, Some("mir"), B::File),
        (P::Linux, None, B::File),
        (P::MacOs, None, B::MacOs),
        (P::MacOs, Some("wayland"), B::MacOs),
        (P::Other, None, B::File),
        (P::Other, Some("x11"), B::File),
    ] {
        assert_eq!(
            select_backend(platform, session),
            expected,
            "{platform:?} {session:?}"
        );
    }
}

// ---- commands of each backend ------------------------------------------------------------------

#[test]
fn wayland_writes_the_clipboard_and_the_primary_selection() {
    let (runner, dir) = (FakeRunner::default(), TempDir::new());
    clipboard(ClipboardBackend::Wayland, &runner, &dir).set_text("héllo\n");
    assert_eq!(
        runner.log(),
        ["wl-copy < \"héllo\\n\"", "wl-copy --primary < \"héllo\\n\""]
    );
    // Both succeeded: the file is untouched.
    assert!(!FileClipboard::new(dir.path(), "tester").path().exists());
}

#[test]
fn wayland_reads_without_a_trailing_newline_and_normalizes_crlf() {
    let (runner, dir) = (FakeRunner::answering(b"a\r\nb\r\n"), TempDir::new());
    let text = clipboard(ClipboardBackend::Wayland, &runner, &dir).text();
    assert_eq!(runner.log(), ["wl-paste --no-newline"]);
    assert_eq!(text.as_deref(), Some("a\nb\n"));
}

#[test]
fn x11_writes_primary_then_clipboard_and_reads_the_clipboard() {
    let (runner, dir) = (FakeRunner::answering("grün".as_bytes()), TempDir::new());
    let mut clip = clipboard(ClipboardBackend::X11, &runner, &dir);
    clip.set_text("x\ny");
    assert_eq!(clip.text().as_deref(), Some("grün"));
    assert_eq!(
        runner.log(),
        [
            "xclip -selection primary < \"x\\ny\"",
            "xclip -selection clipboard < \"x\\ny\"",
            "xclip -selection clipboard -o",
        ]
    );
}

#[test]
fn macos_uses_pbcopy_and_pbpaste() {
    let (runner, dir) = (FakeRunner::answering(b"one\r\ntwo"), TempDir::new());
    let mut clip = clipboard(ClipboardBackend::MacOs, &runner, &dir);
    assert_eq!(clip.backend(), ClipboardBackend::MacOs);
    clip.set_text("🐵");
    assert_eq!(clip.text().as_deref(), Some("one\ntwo"));
    assert_eq!(runner.log(), ["pbcopy < \"🐵\"", "pbpaste"]);
}

#[test]
fn the_file_backend_never_runs_a_command() {
    let (runner, dir) = (FakeRunner::default(), TempDir::new());
    let mut clip = clipboard(ClipboardBackend::File, &runner, &dir);
    clip.set_text("a\r\nb");
    // Only reads are normalized: the file keeps what was written.
    assert_eq!(clip.text().as_deref(), Some("a\nb"));
    assert!(runner.log().is_empty());
}

// ---- fallback to the file ----------------------------------------------------------------------

#[test]
fn a_failing_write_falls_back_to_the_file() {
    let dir = TempDir::new();
    for (backend, fail_from) in [
        (ClipboardBackend::Wayland, 0),
        (ClipboardBackend::Wayland, 1), // the primary selection fails after the clipboard
        (ClipboardBackend::X11, 0),
        (ClipboardBackend::X11, 1),
        (ClipboardBackend::MacOs, 0),
    ] {
        let runner = FakeRunner::failing_from(fail_from);
        let file = FileClipboard::new(dir.path(), "tester");
        let _ = std::fs::remove_file(file.path());
        clipboard(backend, &runner, &dir).set_text("saved");
        assert_eq!(
            file.read().unwrap(),
            "saved",
            "{backend:?} from {fail_from}"
        );
    }
}

#[test]
fn a_failing_read_falls_back_to_the_file() {
    let dir = TempDir::new();
    FileClipboard::new(dir.path(), "tester")
        .write("from file\r\nline")
        .unwrap();
    for backend in [
        ClipboardBackend::Wayland,
        ClipboardBackend::X11,
        ClipboardBackend::MacOs,
    ] {
        let runner = FakeRunner::failing_from(0);
        let text = clipboard(backend, &runner, &dir).text();
        assert_eq!(text.as_deref(), Some("from file\nline"), "{backend:?}");
    }
}

#[test]
fn output_that_is_not_utf8_falls_back_to_the_file() {
    let (runner, dir) = (FakeRunner::answering(&[0xff, 0xfe]), TempDir::new());
    FileClipboard::new(dir.path(), "tester")
        .write("ok")
        .unwrap();
    let text = clipboard(ClipboardBackend::MacOs, &runner, &dir).text();
    assert_eq!(text.as_deref(), Some("ok"));
}

#[test]
fn an_empty_fallback_reads_as_empty_text() {
    let (runner, dir) = (FakeRunner::failing_from(0), TempDir::new());
    let text = clipboard(ClipboardBackend::X11, &runner, &dir).text();
    assert_eq!(text.as_deref(), Some(""));
}

#[test]
fn a_corrupt_fallback_file_is_unavailable() {
    let (runner, dir) = (FakeRunner::failing_from(0), TempDir::new());
    std::fs::write(FileClipboard::new(dir.path(), "tester").path(), "***").unwrap();
    assert_eq!(clipboard(ClipboardBackend::X11, &runner, &dir).text(), None);
}

// ---- the real process runner -------------------------------------------------------------------

#[test]
fn system_runner_reads_stdout_and_reports_failures() {
    let runner = SystemRunner;
    assert_eq!(runner.read("printf", &["a\\r\\nb"]).unwrap(), b"a\r\nb");
    assert!(runner.read("false", &[]).is_err());
    let missing = runner.read("affe-no-such-clipboard-tool", &[]).unwrap_err();
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
}

#[test]
fn system_runner_feeds_stdin_and_checks_the_exit_status() {
    let runner = SystemRunner;
    runner.write("cat", &[], b"hello").unwrap();
    // The child exits with status 3 after reading nothing.
    assert!(runner.write("sh", &["-c", "exit 3"], b"x").is_err());
    assert!(
        runner
            .write("affe-no-such-clipboard-tool", &[], b"x")
            .is_err()
    );
}

// ---- the shared handle -------------------------------------------------------------------------

#[test]
fn shared_clipboard_clones_use_the_same_clipboard() {
    let memory = MemoryClipboard::new();
    let mut a = SharedClipboard::new(memory.clone());
    let mut b = a.clone();
    a.set_text("shared");
    assert_eq!(b.text().as_deref(), Some("shared"));
    assert_eq!(memory.contents(), "shared");
}
