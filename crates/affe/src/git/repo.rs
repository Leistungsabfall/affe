//! Finding the repository of a file (the helpers of `update_git_info.run`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// `os.path.realpath(path)`: symbolic links resolved, and a file that does not exist (yet) is
/// resolved through its directory. `None` if not even the directory can be resolved.
pub fn real_path(path: &Path) -> Option<PathBuf> {
    match fs::canonicalize(path) {
        Ok(real) => Some(real),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let name = path.file_name()?;
            let dir = match path.parent() {
                Some(dir) if !dir.as_os_str().is_empty() => dir,
                _ => Path::new("."),
            };
            Some(fs::canonicalize(dir).ok()?.join(name))
        }
        Err(_) => None,
    }
}

/// The directory that contains `.git` (a directory, or a file for worktrees and submodules),
/// searched from the directory of `file_path` upwards (`get_git_dir_for_file`).
///
/// This runs every tick, so it looks the entry up (one `lstat`) where Python lists the directory
/// and looks for the name in the list: the same answer, except for a directory that may be
/// entered but not listed, and without reading a directory of 100 000 files every second.
pub fn find_git_dir(file_path: &Path) -> Option<PathBuf> {
    file_path
        .ancestors()
        .skip(1)
        .find(|dir| fs::symlink_metadata(dir.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

/// `file_path` relative to `git_dir` (`foo/bla.txt` for `/home/git_dir/foo/bla.txt`); the path
/// itself if it is not below it.
pub fn relative_path(file_path: &Path, git_dir: &Path) -> PathBuf {
    file_path
        .strip_prefix(git_dir)
        .unwrap_or(file_path)
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::testutil::TempDir;

    #[test]
    fn the_git_dir_is_the_nearest_directory_with_a_dot_git_entry() {
        let dir = TempDir::new();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(root.join("repo/.git")).unwrap();
        fs::create_dir_all(root.join("repo/sub/deeper")).unwrap();
        fs::write(root.join("repo/sub/deeper/f.txt"), "x").unwrap();
        assert_eq!(
            find_git_dir(&root.join("repo/sub/deeper/f.txt")),
            Some(root.join("repo"))
        );
        // A nested repository wins over the outer one.
        fs::create_dir_all(root.join("repo/sub/.git")).unwrap();
        assert_eq!(
            find_git_dir(&root.join("repo/sub/deeper/f.txt")),
            Some(root.join("repo/sub"))
        );
    }

    #[test]
    fn a_dot_git_file_counts_for_worktrees_and_submodules() {
        let dir = TempDir::new();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(root.join("wt")).unwrap();
        fs::write(root.join("wt/.git"), "gitdir: /elsewhere\n").unwrap();
        assert_eq!(find_git_dir(&root.join("wt/f.txt")), Some(root.join("wt")));
    }

    #[test]
    fn real_path_resolves_links_and_missing_files() {
        let dir = TempDir::new();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::write(root.join("a.txt"), "x").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("a.txt"), root.join("link.txt")).unwrap();
            assert_eq!(real_path(&root.join("link.txt")), Some(root.join("a.txt")));
        }
        assert_eq!(real_path(&root.join("new.txt")), Some(root.join("new.txt")));
        assert_eq!(real_path(&root.join("no/such/dir/f.txt")), None);
    }

    #[test]
    fn relative_paths() {
        let git_dir = Path::new("/home/git_dir");
        assert_eq!(
            relative_path(Path::new("/home/git_dir/foo/bla.txt"), git_dir),
            Path::new("foo/bla.txt")
        );
        assert_eq!(
            relative_path(Path::new("/elsewhere/x"), git_dir),
            Path::new("/elsewhere/x")
        );
    }
}
