//! Running `git` (the Python `run_command` and `run_git` of `149165e:src/util/git_helper.py`).
//!
//! No shell is involved: the arguments (file paths among them) are passed as they are and need no
//! quoting. Standard input is closed and standard error is discarded. A program that cannot be
//! started (not installed, not executable, the working directory is gone) is not an error: the
//! return code is [`COMMAND_NOT_FOUND`] (127, as a shell reports it) and the output empty, so
//! the callers treat "git is missing" like "git has nothing to say" and nothing panics.
//!
//! The commands are slow compared with a keystroke: they only ever run on the background worker
//! ([`super::GitInfo`]), never on the UI thread.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

/// The return code of a program that could not be started.
pub const COMMAND_NOT_FOUND: i32 = 127;

/// Runs `program` with `args` in `cwd` (the current directory if `None`) without a shell and
/// returns its exit code and standard output. See the module docs for what "cannot be started"
/// gives. A program ended by a signal returns the negative signal number, like Python.
pub fn run_command(program: &str, args: &[&OsStr], cwd: Option<&Path>) -> (i32, Vec<u8>) {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    match command.output() {
        Ok(output) => (exit_code(&output.status), output.stdout),
        Err(_) => (COMMAND_NOT_FOUND, Vec::new()),
    }
}

fn exit_code(status: &std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return -signal;
        }
    }
    status.code().unwrap_or(-1)
}

/// What the git task asks of the system: the commands of `git`, run in the git directory. A trait
/// so that the tests can count the calls and simulate a missing `git`.
pub trait GitRunner: Send {
    /// Runs `git args…` in `cwd`; see [`run_command`].
    fn run(&self, cwd: &Path, args: &[&OsStr]) -> (i32, Vec<u8>);

    /// Whether `git` can be found (`shutil.which('git') is not None`).
    fn available(&self) -> bool;
}

/// The real `git` of the `PATH`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemGit;

impl GitRunner for SystemGit {
    fn run(&self, cwd: &Path, args: &[&OsStr]) -> (i32, Vec<u8>) {
        run_command("git", args, Some(cwd))
    }

    fn available(&self) -> bool {
        which("git")
    }
}

/// Whether an executable file `name` is in a directory of the `PATH`.
pub fn which(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| is_executable(&dir.join(name)))
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// `&str` as the argument type of [`GitRunner::run`], to keep the calls short.
pub fn arg(text: &str) -> &OsStr {
    OsStr::new(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_program_is_127_with_no_output() {
        // Port of `test_run_command_missing_executable`.
        assert_eq!(
            run_command("affe-command-that-does-not-exist", &[], None),
            (COMMAND_NOT_FOUND, Vec::new())
        );
    }

    #[test]
    fn a_missing_working_directory_is_127_too() {
        let dir = Path::new("/affe/no/such/directory");
        assert_eq!(
            run_command("git", &[arg("--version")], Some(dir)),
            (COMMAND_NOT_FOUND, Vec::new())
        );
    }

    #[test]
    fn the_output_and_the_exit_code_are_returned_without_a_shell() {
        if !which("sh") {
            return;
        }
        // `;` and `$` reach the program as plain text: nothing interprets them.
        let (code, out) = run_command("echo", &[arg("a b;$HOME")], None);
        assert_eq!((code, out), (0, b"a b;$HOME\n".to_vec()));
        let (code, out) = run_command("sh", &[arg("-c"), arg("echo x; exit 3")], None);
        assert_eq!((code, out), (3, b"x\n".to_vec()));
    }

    #[test]
    fn which_finds_programs_on_the_path() {
        assert!(!which("affe-command-that-does-not-exist"));
        assert!(which("sh") || cfg!(not(unix)));
    }
}
