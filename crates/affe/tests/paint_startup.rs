//! Startup validation of paint files (Requirement 3.5): a paint file that cannot be read is
//! reported on standard error, with exit status 1, and the terminal UI is never entered.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("affe-paint-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bz2(data: &[u8]) -> Vec<u8> {
    let mut encoder = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::new(1));
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// Runs `affe <name>` in `dir` without a terminal.
fn run_affe(dir: &Path, name: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_affe"))
        .arg(name)
        .current_dir(dir)
        .env("AFFE_HEADLESS", "1")
        .stdin(Stdio::null())
        .output()
        .expect("the affe binary starts")
}

/// The exit status is 1, standard error names the file and says what is wrong, and neither
/// stream holds a terminal escape sequence (in particular not "enter the alternate screen").
fn assert_rejected(output: &Output, name: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains(name),
        "stderr does not name the file: {stderr}"
    );
    assert!(stderr.contains("can't open"), "{stderr}");
    for text in [&stderr, &stdout] {
        assert!(
            !text.contains('\x1b'),
            "terminal escape sequence in {text:?}"
        );
        assert!(!text.contains("\x1b[?1049h"));
    }
    assert!(stdout.is_empty(), "stdout: {stdout}");
}

#[test]
fn a_corrupt_legacy_paint_file_exits_with_status_1_before_the_ui_starts() {
    let dir = TempDir::new("corrupt");
    let content: Vec<u8> = (0..300u32).map(|i| (i * 7 + 3) as u8).collect();
    std::fs::write(dir.path().join("foo.paint"), &content).unwrap();
    let output = run_affe(dir.path(), "foo.paint");
    assert_rejected(&output, "foo.paint");
    // The file is left alone.
    assert_eq!(
        std::fs::read(dir.path().join("foo.paint")).unwrap(),
        content
    );
}

#[test]
fn a_truncated_legacy_paint_file_is_rejected() {
    let dir = TempDir::new("truncated");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy_tiny_p4.bz2");
    let bytes = std::fs::read(fixture).unwrap();
    std::fs::write(dir.path().join("old.paint"), &bytes[..bytes.len() / 2]).unwrap();
    assert_rejected(&run_affe(dir.path(), "old.paint"), "old.paint");
}

#[test]
fn a_legacy_pickle_of_another_class_is_rejected_and_nothing_runs() {
    let dir = TempDir::new("exploit");
    let marker = dir.path().join("pwned");
    let command = format!("touch {}", marker.display());
    let mut pickle = b"\x80\x02cos\nsystem\nX".to_vec();
    pickle.extend((command.len() as u32).to_le_bytes());
    pickle.extend(command.as_bytes());
    pickle.extend(b"\x85R.");
    std::fs::write(dir.path().join("evil.paint"), bz2(&pickle)).unwrap();
    let output = run_affe(dir.path(), "evil.paint");
    assert_rejected(&output, "evil.paint");
    assert!(!marker.exists(), "the pickle was executed");
}

#[test]
fn a_paint_text_file_that_is_not_utf8_is_rejected() {
    let dir = TempDir::new("text");
    std::fs::write(dir.path().join("pic.paint.txt"), [0xff, 0xfe, b'x', b'\n']).unwrap();
    assert_rejected(&run_affe(dir.path(), "pic.paint.txt"), "pic.paint.txt");
}
