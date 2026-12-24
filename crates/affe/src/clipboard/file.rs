//! The file clipboard (`149165e:src/clipboards/file_clipboard.py`): the fallback when no system clipboard
//! is available or a clipboard command fails.
//!
//! The text lives base64-encoded (UTF-8) in `<tmpdir>/affe_clipboard_<user>`, the very file the
//! Python editor uses, so both editors share it. The file is created with mode 0600 (Python
//! `chmod`s *after* writing, which leaves a window with the umask's permissions; creating it
//! private closes that). A missing file reads as the empty string.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::base64;

/// The clipboard file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboard {
    path: PathBuf,
}

impl FileClipboard {
    /// The clipboard file of `user` inside `dir` (`<dir>/affe_clipboard_<user>`).
    pub fn new(dir: &Path, user: &str) -> FileClipboard {
        FileClipboard {
            path: dir.join(format!("affe_clipboard_{user}")),
        }
    }

    /// The file for this process: `$TMPDIR` (or `/tmp`) and the user from [`current_user`].
    pub fn from_env() -> FileClipboard {
        FileClipboard::new(&std::env::temp_dir(), &current_user())
    }

    /// The path of the clipboard file.
    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Replaces the clipboard contents: base64 of the UTF-8 text, mode 0600. Refuses to write
    /// through a symlink (the file lives in a world-writable directory).
    pub fn write(&self, text: &str) -> io::Result<()> {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the clipboard file is a symbolic link",
            ));
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&self.path)?;
        // `mode` only applies to a newly created file.
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(base64::encode(text.as_bytes()).as_bytes())
    }

    /// The clipboard contents; a missing file is the empty string. A file that is not valid
    /// base64 of UTF-8 text is an [`io::ErrorKind::InvalidData`] error.
    pub fn read(&self) -> io::Result<String> {
        let encoded = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
            Err(e) => return Err(e),
        };
        String::from_utf8(base64::decode(&encoded)?)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

/// The user name for the file name: `$USER` (like Python), else the numeric uid of this process
/// (std only: the owner of `/proc/self`, so Linux), else empty (as Python does without `$USER`).
pub fn current_user() -> String {
    user_name(std::env::var("USER").ok().as_deref())
}

fn user_name(env_user: Option<&str>) -> String {
    if let Some(user) = env_user.filter(|u| !u.is_empty()) {
        return user.to_owned();
    }
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self").map_or_else(|_| String::new(), |m| m.uid().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::testutil::TempDir;
    use proptest::prelude::*;

    #[test]
    fn path_is_affe_clipboard_user_inside_the_temp_dir() {
        let dir = TempDir::new();
        let clip = FileClipboard::new(dir.path(), "alice");
        assert_eq!(clip.path(), dir.join("affe_clipboard_alice"));
    }

    #[test]
    fn missing_file_reads_as_empty() {
        let dir = TempDir::new();
        assert_eq!(FileClipboard::new(dir.path(), "u").read().unwrap(), "");
    }

    #[test]
    fn write_creates_a_private_base64_file() {
        let dir = TempDir::new();
        let clip = FileClipboard::new(dir.path(), "u");
        clip.write("héllo\n🐵").unwrap();
        let raw = fs::read_to_string(clip.path()).unwrap();
        assert_eq!(raw, base64::encode("héllo\n🐵".as_bytes()));
        assert_eq!(raw, "aMOpbGxvCvCfkLU=");
        let mode = fs::metadata(clip.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(clip.read().unwrap(), "héllo\n🐵");
    }

    #[test]
    fn write_tightens_the_mode_of_an_existing_file_and_replaces_its_content() {
        let dir = TempDir::new();
        let clip = FileClipboard::new(dir.path(), "u");
        fs::write(clip.path(), "a much longer previous content").unwrap();
        fs::set_permissions(clip.path(), fs::Permissions::from_mode(0o644)).unwrap();
        clip.write("x").unwrap();
        assert_eq!(fs::read_to_string(clip.path()).unwrap(), "eA==");
        let mode = fs::metadata(clip.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn reads_what_python_wrote() {
        let dir = TempDir::new();
        let clip = FileClipboard::new(dir.path(), "u");
        fs::write(clip.path(), "YWJjCmRlZg==").unwrap();
        assert_eq!(clip.read().unwrap(), "abc\ndef");
    }

    #[test]
    fn a_corrupt_file_is_an_error() {
        let dir = TempDir::new();
        let clip = FileClipboard::new(dir.path(), "u");
        fs::write(clip.path(), "not base64!").unwrap();
        assert!(clip.read().is_err());
        fs::write(clip.path(), base64::encode(&[0xff, 0xfe])).unwrap();
        assert!(clip.read().is_err());
    }

    #[test]
    fn refuses_to_write_through_a_symlink() {
        let dir = TempDir::new();
        let target = dir.join("target");
        fs::write(&target, "keep").unwrap();
        let clip = FileClipboard::new(dir.path(), "u");
        std::os::unix::fs::symlink(&target, clip.path()).unwrap();
        assert!(clip.write("x").is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    }

    #[test]
    fn user_comes_from_the_environment_with_a_fallback() {
        assert_eq!(user_name(Some("bob")), "bob");
        // Without a (non-empty) $USER the numeric uid (Linux) or nothing (elsewhere) is used.
        let fallback = user_name(None);
        assert_eq!(user_name(Some("")), fallback);
        assert!(fallback.chars().all(|c| c.is_ascii_digit()));
    }

    proptest! {
        // Property 34: the file backend round-trips arbitrary text.
        #[test]
        fn property_34_round_trips_any_text(text in any::<String>()) {
            let dir = TempDir::new();
            let clip = FileClipboard::new(dir.path(), "p");
            clip.write(&text).unwrap();
            prop_assert_eq!(clip.read().unwrap(), text);
        }
    }
}
