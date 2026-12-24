//! File validation, reading and writing (Requirements 12 and 13; `check_for_file`, `read_file` and
//! the write half of `handle_save` in the Python editor).
//!
//! Nothing here prints or exits: [`check_for_file`] returns a [`FileCheck`] and `main` maps it to a
//! message ([`FileCheck::message`]) and an exit code, so every case can be tested with temporary
//! directories.
//!
//! Permission checks *try* the operation (open for reading, open for writing without truncating)
//! instead of calling `access(2)` like Python's `os.access`. The result is the same for ordinary
//! users, it needs no `unsafe`/`libc`, and it also reports read-only file systems and ACLs
//! correctly. As root every open succeeds, which is exactly Python's "and not root" exemption.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use igel::Rope;

/// The outcome of [`check_for_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileCheck {
    /// The file can be opened (it exists and is usable, or it is a new file that can be created).
    Ready,
    /// The file exists but is not writable: ask the user whether to continue read-only.
    ReadOnlyPrompt,
    /// The path is a directory (exit status 1).
    IsDirectory,
    /// The file exists but cannot be read (exit status 1).
    NotReadable,
    /// The parent directory of the (new) file does not exist (exit status 1).
    MissingDirectory(PathBuf),
    /// The new file cannot be created in its directory (exit status 1).
    CannotCreate,
}

impl FileCheck {
    /// The text Python prints for this outcome (stdout, every line ends with `\n`, including the
    /// blank line at the end of most messages), or `None` for [`FileCheck::Ready`].
    pub fn message(&self, path: &Path) -> Option<String> {
        let sudo = format!("Try using sudo:\n\n    sudo affe {}\n\n", path.display());
        Some(match self {
            FileCheck::Ready => return None,
            FileCheck::IsDirectory => {
                "I can't handle directories. Please give me a file:\n\n  affe <file>\n\n".to_owned()
            }
            FileCheck::NotReadable => format!("Can't open file for reading.\n{sudo}"),
            FileCheck::ReadOnlyPrompt => format!(
                "Can't open file for writing.\n{sudo}Press Enter to continue in read-only mode or Ctrl+C to quit...\n"
            ),
            FileCheck::MissingDirectory(dir) => format!(
                "Directory \"{0}\" does not exist.\nCreate with:\n\n    (sudo) mkdir -p {0}\n\n",
                dir.display()
            ),
            FileCheck::CannotCreate => format!("Can't create file in this directory.\n{sudo}"),
        })
    }

    /// The process exit status for outcomes that end the program (`None` if Affe goes on).
    pub fn exit_status(&self) -> Option<u8> {
        match self {
            FileCheck::Ready | FileCheck::ReadOnlyPrompt => None,
            FileCheck::IsDirectory
            | FileCheck::NotReadable
            | FileCheck::MissingDirectory(_)
            | FileCheck::CannotCreate => Some(1),
        }
    }
}

/// Validates the path argument (all cases of Requirement 12 except "no path argument", which
/// `main` handles before getting here).
///
/// `ignore_readonly` (`--print`) suppresses [`FileCheck::ReadOnlyPrompt`]. The order of the
/// checks is Python's: directory, unreadable, read-only, missing parent directory, new file.
///
/// Deviations (all edge cases Python mishandles): a path that exists but is neither a regular file
/// nor a directory (device, FIFO) and a dangling symlink are accepted as they are, where Python
/// would create and *delete* the path as its writability test; the writability test of a new file
/// uses `create_new`, so it can never truncate or remove something that already exists.
pub fn check_for_file(path: &Path, ignore_readonly: bool) -> FileCheck {
    match fs::metadata(path) {
        Ok(meta) if meta.is_dir() => FileCheck::IsDirectory,
        Ok(meta) if meta.is_file() => {
            if File::open(path).is_err() {
                FileCheck::NotReadable
            } else if !ignore_readonly && OpenOptions::new().write(true).open(path).is_err() {
                FileCheck::ReadOnlyPrompt
            } else {
                FileCheck::Ready
            }
        }
        Ok(_) => FileCheck::Ready,
        Err(_) if fs::symlink_metadata(path).is_ok() => FileCheck::Ready,
        Err(_) => {
            if let Some(dir) = path.parent()
                && !dir.as_os_str().is_empty()
                && !dir.exists()
            {
                return FileCheck::MissingDirectory(dir.to_path_buf());
            }
            if can_create(path) {
                FileCheck::Ready
            } else {
                FileCheck::CannotCreate
            }
        }
    }
}

/// Creates and removes `path` to prove that a new file can be written there.
fn can_create(path: &Path) -> bool {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => {
            drop(file);
            fs::remove_file(path).is_ok()
        }
        Err(_) => false,
    }
}

/// Replaces CRLF and lone CR by LF (Python's universal newlines).
pub fn normalize_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Decodes `bytes` as UTF-8, falling back to Latin-1 (which cannot fail: every byte is the code
/// point of the same value), and normalizes the line endings.
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => normalize_newlines(text),
        Err(_) => {
            let latin1: String = bytes.iter().map(|&b| char::from(b)).collect();
            normalize_newlines(&latin1)
        }
    }
}

/// Reads `path` (Requirement 13). A missing file gives empty text (a new file); other errors
/// (permissions, a directory, I/O) are returned.
pub fn read_file(path: &Path) -> io::Result<String> {
    match fs::read(path) {
        Ok(bytes) => Ok(decode(&bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// Writes `text` to `path` as UTF-8, **in place**: the existing file is opened and truncated
/// (not replaced by a temporary file and a rename), so its inode, permissions, ownership and hard
/// links survive, like Python's `open(path, 'w')`. A new file gets the default permissions.
pub fn write_file(path: &Path, text: &Rope) -> io::Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    let mut out = BufWriter::new(file);
    for chunk in text.chunks() {
        out.write_all(chunk.as_bytes())?;
    }
    out.flush()
}

#[cfg(test)]
pub(crate) mod testutil {
    //! A minimal temporary directory (no extra dependency) shared by the tests.

    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new() -> TempDir {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "affe-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }

        pub fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            // Permissions may have been removed by a test; restore them so the tree can go.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            }
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::TempDir;
    use super::*;

    #[test]
    fn existing_regular_file_is_ready() {
        let dir = TempDir::new();
        let file = dir.join("a.txt");
        fs::write(&file, "x").unwrap();
        assert_eq!(check_for_file(&file, false), FileCheck::Ready);
        assert_eq!(FileCheck::Ready.message(&file), None);
        assert_eq!(FileCheck::Ready.exit_status(), None);
    }

    #[test]
    fn directory_is_rejected_with_status_1() {
        let dir = TempDir::new();
        let check = check_for_file(dir.path(), false);
        assert_eq!(check, FileCheck::IsDirectory);
        assert_eq!(check.exit_status(), Some(1));
        let message = check.message(dir.path()).unwrap();
        assert!(message.starts_with("I can't handle directories. Please give me a file:"));
        assert!(message.ends_with("  affe <file>\n\n"));
    }

    #[test]
    fn missing_parent_directory_suggests_mkdir() {
        let dir = TempDir::new();
        let file = dir.join("no/such/dir/new.txt");
        let check = check_for_file(&file, false);
        assert_eq!(check, FileCheck::MissingDirectory(dir.join("no/such/dir")));
        assert_eq!(check.exit_status(), Some(1));
        let message = check.message(&file).unwrap();
        assert!(message.contains(&format!(
            "Directory \"{}\" does not exist.",
            dir.join("no/such/dir").display()
        )));
        assert!(message.contains(&format!(
            "    (sudo) mkdir -p {}",
            dir.join("no/such/dir").display()
        )));
    }

    #[test]
    fn new_file_in_writable_directory_is_ready_and_leaves_no_trace() {
        let dir = TempDir::new();
        let file = dir.join("new.txt");
        assert_eq!(check_for_file(&file, false), FileCheck::Ready);
        assert!(!file.exists(), "the writability probe must be removed");
    }

    #[test]
    fn bare_file_name_has_no_directory_to_check() {
        // `dirname('x') == ''` in Python: the current directory is not checked for existence.
        let name = format!("affe-probe-{}.tmp", std::process::id());
        let path = Path::new(&name);
        assert_eq!(check_for_file(path, false), FileCheck::Ready);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_is_left_alone() {
        let dir = TempDir::new();
        let link = dir.join("link");
        std::os::unix::fs::symlink(dir.join("target"), &link).unwrap();
        assert_eq!(check_for_file(&link, false), FileCheck::Ready);
        assert!(fs::symlink_metadata(&link).is_ok(), "the link must survive");
        assert!(!dir.join("target").exists());
    }

    #[cfg(unix)]
    mod permissions {
        use std::os::unix::fs::PermissionsExt;

        use super::*;

        fn chmod(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        /// Root (and some sandboxes) ignore permission bits: the Python code exempts root too.
        fn permissions_enforced(dir: &TempDir) -> bool {
            let probe = dir.join("probe");
            fs::write(&probe, "x").unwrap();
            chmod(&probe, 0o000);
            let enforced = File::open(&probe).is_err();
            chmod(&probe, 0o600);
            enforced
        }

        #[test]
        fn unreadable_file_is_rejected_with_a_sudo_hint() {
            let dir = TempDir::new();
            if !permissions_enforced(&dir) {
                return;
            }
            let file = dir.join("secret.txt");
            fs::write(&file, "x").unwrap();
            chmod(&file, 0o000);
            let check = check_for_file(&file, false);
            assert_eq!(check, FileCheck::NotReadable);
            assert_eq!(check.exit_status(), Some(1));
            let message = check.message(&file).unwrap();
            assert!(message.starts_with("Can't open file for reading.\nTry using sudo:"));
            assert!(message.contains(&format!("    sudo affe {}", file.display())));
            // `--print` does not make an unreadable file readable.
            assert_eq!(check_for_file(&file, true), FileCheck::NotReadable);
        }

        #[test]
        fn read_only_file_prompts_unless_printing() {
            let dir = TempDir::new();
            if !permissions_enforced(&dir) {
                return;
            }
            let file = dir.join("ro.txt");
            fs::write(&file, "x").unwrap();
            chmod(&file, 0o444);
            let check = check_for_file(&file, false);
            assert_eq!(check, FileCheck::ReadOnlyPrompt);
            assert_eq!(check.exit_status(), None);
            let message = check.message(&file).unwrap();
            assert!(message.starts_with("Can't open file for writing.\nTry using sudo:"));
            assert!(
                message.ends_with(
                    "\n\nPress Enter to continue in read-only mode or Ctrl+C to quit...\n"
                )
            );
            assert_eq!(check_for_file(&file, true), FileCheck::Ready);
        }

        #[test]
        fn new_file_in_non_writable_directory_cannot_be_created() {
            let dir = TempDir::new();
            if !permissions_enforced(&dir) {
                return;
            }
            let locked = dir.join("locked");
            fs::create_dir(&locked).unwrap();
            chmod(&locked, 0o555);
            let file = locked.join("new.txt");
            let check = check_for_file(&file, false);
            chmod(&locked, 0o755);
            assert_eq!(check, FileCheck::CannotCreate);
            assert_eq!(check.exit_status(), Some(1));
            assert!(
                check
                    .message(&file)
                    .unwrap()
                    .starts_with("Can't create file in this directory.\nTry using sudo:")
            );
        }
    }

    #[test]
    fn read_file_decodes_utf8() {
        let dir = TempDir::new();
        let file = dir.join("u.txt");
        fs::write(&file, "héllo 世界 🐵\n").unwrap();
        assert_eq!(read_file(&file).unwrap(), "héllo 世界 🐵\n");
    }

    #[test]
    fn read_file_falls_back_to_latin1() {
        let dir = TempDir::new();
        let file = dir.join("l.txt");
        fs::write(&file, b"caf\xe9 \xff\n").unwrap();
        assert_eq!(read_file(&file).unwrap(), "café ÿ\n");
    }

    #[test]
    fn read_file_normalizes_crlf_and_cr() {
        let dir = TempDir::new();
        let file = dir.join("n.txt");
        fs::write(&file, "a\r\nb\rc\n\r\r\nd").unwrap();
        assert_eq!(read_file(&file).unwrap(), "a\nb\nc\n\n\nd");
        // Also in the Latin-1 path.
        fs::write(&file, b"\xe9\r\n\xe9\r").unwrap();
        assert_eq!(read_file(&file).unwrap(), "é\né\n");
    }

    #[test]
    fn missing_file_reads_as_empty_text() {
        let dir = TempDir::new();
        assert_eq!(read_file(&dir.join("nope.txt")).unwrap(), "");
    }

    #[test]
    fn reading_a_directory_is_an_error() {
        let dir = TempDir::new();
        assert!(read_file(dir.path()).is_err());
    }

    #[test]
    fn write_file_writes_utf8_and_replaces_old_content() {
        let dir = TempDir::new();
        let file = dir.join("w.txt");
        fs::write(&file, "a much longer old content that must disappear").unwrap();
        write_file(&file, &Rope::from_str("héllo 🐵\nx\n")).unwrap();
        assert_eq!(fs::read(&file).unwrap(), "héllo 🐵\nx\n".as_bytes());
    }

    #[cfg(unix)]
    #[test]
    fn write_file_keeps_inode_and_permissions() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = TempDir::new();
        let file = dir.join("keep.txt");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        let before = fs::metadata(&file).unwrap();
        write_file(&file, &Rope::from_str("new\n")).unwrap();
        let after = fs::metadata(&file).unwrap();
        assert_eq!(before.ino(), after.ino());
        assert_eq!(after.permissions().mode() & 0o777, 0o640);
        assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
    }

    #[test]
    fn write_file_creates_a_new_file() {
        let dir = TempDir::new();
        let file = dir.join("created.txt");
        write_file(&file, &Rope::from_str("x\n")).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "x\n");
    }
}
