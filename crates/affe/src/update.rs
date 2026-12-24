//! `affe --update`: looks up the latest release and, after a confirmation, runs the installer.
//!
//! This is the port of Python's `update()`. There is no HTTP crate: the network is `curl`, started
//! through the [`System`] trait so that the tests can replace it. The flow is:
//!
//! 1. Refuse to run for the local `dev` version and on unsupported platforms (exit 1).
//! 2. Ask the redirect of `https://github.com/Leistungsabfall/affe/releases/latest` for the latest
//!    version (`curl -w %{url_effective}`; no API rate limit). If that is not a `x.y.z` version,
//!    fall back to the `tag_name` of the GitHub API.
//! 3. Compare with the local version: equal (exit 0), older (ask `(y/n)`, then download
//!    `https://affe.sh/install` and run it with `sh`), or newer (the "What did you do?" message,
//!    exit 1).

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::clipboard::Platform;

const REPO_URL: &str = "https://github.com/Leistungsabfall/affe";
const API_URL: &str = "https://api.github.com/repos/Leistungsabfall/affe/releases/latest";
const INSTALL_URL: &str = "https://affe.sh/install";
/// Seconds that each `curl` call may take.
const TIMEOUT: &str = "10";

/// What `--update` needs from the system: processes and a temporary directory.
pub trait System {
    /// Runs `program` with `args` and returns its stdout. A non-zero exit status, and a program
    /// that cannot be started (for example, `curl` is not installed), is an error.
    fn capture(&self, program: &str, args: &[&str]) -> io::Result<Vec<u8>>;

    /// Runs `program` in `cwd` with the standard streams of Affe (the installer prints its
    /// progress) and returns whether it exited successfully.
    fn run_inherited(&self, program: &str, args: &[&str], cwd: &Path) -> io::Result<bool>;

    /// Creates a new, empty, private (owner-only) temporary directory.
    fn make_temp_dir(&self) -> io::Result<PathBuf>;

    /// Deletes the directory and everything in it. Failures are ignored.
    fn remove_dir(&self, dir: &Path);
}

/// The [`System`] that starts real processes.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemProcesses;

impl System for SystemProcesses {
    fn capture(&self, program: &str, args: &[&str]) -> io::Result<Vec<u8>> {
        let output = Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(io::Error::other(format!(
                "{program} failed: {}",
                output.status
            )))
        }
    }

    fn run_inherited(&self, program: &str, args: &[&str], cwd: &Path) -> io::Result<bool> {
        let status = Command::new(program).args(args).current_dir(cwd).status()?;
        Ok(status.success())
    }

    fn make_temp_dir(&self) -> io::Result<PathBuf> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir = std::env::temp_dir().join(format!("affe-update-{}-{nanos}", std::process::id()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(dir)
    }

    fn remove_dir(&self, dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Runs `--update` against the real system and returns the process exit status.
pub fn run_system(version: &str) -> u8 {
    let stdin = io::stdin();
    let stdout = io::stdout();
    run(
        version,
        Platform::current(),
        &SystemProcesses,
        &mut stdin.lock(),
        &mut stdout.lock(),
    )
}

/// A version `x.y.z` of three numbers.
fn parse_semver(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.');
    let mut next = || {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u64>().ok()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// The value of the `"tag_name"` string in the JSON of the GitHub API (no JSON parser: the key is
/// searched, then the string after it is read, without unescaping; version tags have no escapes).
fn tag_name(json: &str) -> Option<String> {
    let after_key = &json[json.find("\"tag_name\"")? + "\"tag_name\"".len()..];
    let after_colon = after_key.trim_start().strip_prefix(':')?.trim_start();
    let value = after_colon.strip_prefix('"')?;
    Some(value[..value.find('"')?].trim().to_string())
}

/// Why the latest version could not be determined.
enum LookupError {
    /// `curl` failed or is not installed (Python: a `RequestException`).
    Request(io::Error),
    /// Both ways returned something that is not a version (Python: rate limit message).
    NoVersion,
}

fn curl_text(system: &dyn System, args: &[&str]) -> io::Result<String> {
    let mut all = vec!["-fsSL", "--max-time", TIMEOUT];
    all.extend_from_slice(args);
    let bytes = system.capture("curl", &all)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn latest_version(system: &dyn System, out: &mut dyn Write) -> Result<String, LookupError> {
    let url = format!("{REPO_URL}/releases/latest");
    let effective = curl_text(system, &["-o", "/dev/null", "-w", "%{url_effective}", &url])
        .map_err(LookupError::Request)?;
    let candidate = effective.trim().rsplit('/').next().unwrap_or("");
    if parse_semver(candidate).is_some() {
        return Ok(candidate.to_string());
    }
    let _ = writeln!(
        out,
        "Could not fetch latest version from GitHub, trying fallback method."
    );
    let json = curl_text(system, &[API_URL]).map_err(LookupError::Request)?;
    match tag_name(&json) {
        Some(tag) if parse_semver(&tag).is_some() => Ok(tag),
        _ => Err(LookupError::NoVersion),
    }
}

fn fail_request(out: &mut dyn Write, error: &io::Error) -> u8 {
    let _ = write!(
        out,
        "Update failed with the following error:\n\n{error}\n\nPlease try again later and visit https://affe.sh.\n"
    );
    1
}

/// Runs `--update` and returns the exit status; all messages go to `out` (standard output, as in
/// Python), and the confirmation is read from `input`.
pub fn run(
    version: &str,
    platform: Platform,
    system: &dyn System,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> u8 {
    if version == "dev" {
        let _ = writeln!(out, "Preventing update from local \"dev\" version.");
        return 1;
    }
    if platform == Platform::Other {
        let _ = writeln!(out, "Automatic update is not supported on Windows.");
        return 1;
    }
    let Some(current) = parse_semver(version) else {
        let _ = writeln!(
            out,
            "Cannot update from version \"{version}\": it is not a release version (x.y.z)."
        );
        return 1;
    };

    let latest = match latest_version(system, out) {
        Ok(latest) => latest,
        Err(LookupError::Request(error)) => return fail_request(out, &error),
        Err(LookupError::NoVersion) => {
            let _ = writeln!(
                out,
                "Could not fetch latest version due to GitHub API rate limits, try again later."
            );
            return 1;
        }
    };
    // `latest_version` only returns strings that parse.
    let Some(latest_parsed) = parse_semver(&latest) else {
        return 1;
    };

    match current.cmp(&latest_parsed) {
        std::cmp::Ordering::Equal => {
            let _ = writeln!(out, "You already have the latest version ({version}).");
            0
        }
        std::cmp::Ordering::Greater => {
            let _ = writeln!(
                out,
                "Local version ({version}) is newer than version on server ({latest}). What did you do? 🤯"
            );
            1
        }
        std::cmp::Ordering::Less => offer_update(version, &latest, system, input, out),
    }
}

fn offer_update(
    version: &str,
    latest: &str,
    system: &dyn System,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> u8 {
    let _ = writeln!(out, "There is an update available! 🎉");
    let _ = write!(
        out,
        "Do you want to update from {version} to {latest}? (y/n) "
    );
    let _ = out.flush();
    let mut answer = String::new();
    // End of input counts as "no".
    let read = input.read_line(&mut answer).unwrap_or(0);
    if read == 0 || !answer.trim().eq_ignore_ascii_case("y") {
        let _ = writeln!(out, "Aborting update.");
        return 0;
    }

    let _ = writeln!(out, "Downloading installation script.");
    let dir = match system.make_temp_dir() {
        Ok(dir) => dir,
        Err(error) => return fail_request(out, &error),
    };
    let status = download_and_run(system, &dir, out);
    system.remove_dir(&dir);
    status
}

fn download_and_run(system: &dyn System, dir: &Path, out: &mut dyn Write) -> u8 {
    let script = dir.join("install");
    let script_arg = script.to_string_lossy();
    if let Err(error) = curl_text(system, &["-o", &script_arg, INSTALL_URL]) {
        return fail_request(out, &error);
    }
    let _ = write!(out, "Calling installation script.\n\n");
    let _ = out.flush();
    match system.run_inherited("sh", &[&script_arg], dir) {
        Ok(true) => 0,
        Ok(false) => {
            let _ = writeln!(
                out,
                "\nThe installation script failed. affe was not updated."
            );
            1
        }
        Err(error) => fail_request(out, &error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Answers `curl` calls in order from a script and records every call.
    struct Fake {
        /// Results of the successive `capture` calls.
        captures: RefCell<Vec<io::Result<String>>>,
        script_ok: io::Result<bool>,
        calls: RefCell<Vec<String>>,
        removed: RefCell<bool>,
    }

    impl Fake {
        fn new(captures: Vec<io::Result<String>>) -> Fake {
            Fake {
                captures: RefCell::new(captures.into_iter().rev().collect()),
                script_ok: Ok(true),
                calls: RefCell::new(Vec::new()),
                removed: RefCell::new(false),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl System for Fake {
        fn capture(&self, program: &str, args: &[&str]) -> io::Result<Vec<u8>> {
            self.calls
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            self.captures
                .borrow_mut()
                .pop()
                .expect("unexpected call")
                .map(String::into_bytes)
        }

        fn run_inherited(&self, program: &str, args: &[&str], _cwd: &Path) -> io::Result<bool> {
            self.calls
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            match &self.script_ok {
                Ok(ok) => Ok(*ok),
                Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
            }
        }

        fn make_temp_dir(&self) -> io::Result<PathBuf> {
            Ok(PathBuf::from("/tmp/fake-affe-update"))
        }

        fn remove_dir(&self, _dir: &Path) {
            *self.removed.borrow_mut() = true;
        }
    }

    fn redirect(version: &str) -> io::Result<String> {
        Ok(format!("{REPO_URL}/releases/tag/{version}"))
    }

    fn not_found() -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, "No such file or directory")
    }

    fn go(version: &str, platform: Platform, fake: &Fake, answer: &str) -> (u8, String) {
        let mut out = Vec::new();
        let status = run(version, platform, fake, &mut answer.as_bytes(), &mut out);
        (status, String::from_utf8(out).unwrap())
    }

    #[test]
    fn semver_parsing_is_strict_and_numeric() {
        assert_eq!(parse_semver("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("10.20.30"), Some((10, 20, 30)));
        for bad in [
            "",
            "dev",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "v1.2.3",
            "1..3",
            "1.2.3-rc1",
            "+1.2.3",
        ] {
            assert_eq!(parse_semver(bad), None, "{bad:?}");
        }
        assert!(parse_semver("1.10.0") > parse_semver("1.9.9"));
    }

    #[test]
    fn tag_name_is_read_from_api_json() {
        let json = "{\n  \"url\": \"x\",\n  \"tag_name\" : \"1.4.2\",\n  \"name\": \"1.4.2\"\n}";
        assert_eq!(tag_name(json), Some("1.4.2".to_string()));
        assert_eq!(tag_name("{\"message\": \"rate limit\"}"), None);
        assert_eq!(tag_name("{\"tag_name\": 5}"), None);
    }

    #[test]
    fn dev_version_is_refused_without_network() {
        let fake = Fake::new(vec![]);
        let (status, out) = go("dev", Platform::Linux, &fake, "");
        assert_eq!(status, 1);
        assert_eq!(out, "Preventing update from local \"dev\" version.\n");
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn unsupported_platform_is_refused() {
        let fake = Fake::new(vec![]);
        let (status, out) = go("1.0.0", Platform::Other, &fake, "");
        assert_eq!(status, 1);
        assert_eq!(out, "Automatic update is not supported on Windows.\n");
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn non_release_local_version_is_refused() {
        let fake = Fake::new(vec![]);
        let (status, out) = go("1.0.0-rc1", Platform::MacOs, &fake, "");
        assert_eq!(status, 1);
        assert!(out.contains("not a release version"));
    }

    #[test]
    fn equal_version_is_up_to_date() {
        let fake = Fake::new(vec![redirect("2.0.0")]);
        let (status, out) = go("2.0.0", Platform::Linux, &fake, "");
        assert_eq!(status, 0);
        assert_eq!(out, "You already have the latest version (2.0.0).\n");
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].starts_with("curl -fsSL --max-time 10 -o /dev/null -w %{url_effective} "));
        assert!(calls[0].ends_with("/releases/latest"));
    }

    #[test]
    fn newer_local_version_gets_the_what_did_you_do_message() {
        let fake = Fake::new(vec![redirect("1.9.9")]);
        let (status, out) = go("1.10.0", Platform::Linux, &fake, "");
        assert_eq!(status, 1);
        assert_eq!(
            out,
            "Local version (1.10.0) is newer than version on server (1.9.9). What did you do? 🤯\n"
        );
    }

    #[test]
    fn older_version_and_yes_runs_the_installer() {
        let fake = Fake::new(vec![redirect("1.10.0"), Ok(String::new())]);
        let (status, out) = go("1.9.0", Platform::Linux, &fake, "y\n");
        assert_eq!(status, 0);
        assert_eq!(
            out,
            "There is an update available! 🎉\n\
             Do you want to update from 1.9.0 to 1.10.0? (y/n) \
             Downloading installation script.\n\
             Calling installation script.\n\n"
        );
        let calls = fake.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            calls[1],
            "curl -fsSL --max-time 10 -o /tmp/fake-affe-update/install https://affe.sh/install"
        );
        assert_eq!(calls[2], "sh /tmp/fake-affe-update/install");
        assert!(*fake.removed.borrow());
    }

    #[test]
    fn upper_case_y_with_spaces_is_yes() {
        let fake = Fake::new(vec![redirect("1.10.0"), Ok(String::new())]);
        let (status, _) = go("1.9.0", Platform::MacOs, &fake, "  Y  \n");
        assert_eq!(status, 0);
        assert_eq!(fake.calls().len(), 3);
    }

    #[test]
    fn answers_other_than_yes_and_end_of_input_abort() {
        for answer in ["n\n", "\n", "yes\n", ""] {
            let fake = Fake::new(vec![redirect("1.10.0")]);
            let (status, out) = go("1.9.0", Platform::Linux, &fake, answer);
            assert_eq!(status, 0, "{answer:?}");
            assert!(
                out.ends_with("(y/n) Aborting update.\n"),
                "{answer:?}: {out}"
            );
            assert_eq!(fake.calls().len(), 1, "{answer:?}: nothing is downloaded");
        }
    }

    #[test]
    fn failing_installer_gives_exit_status_1() {
        let mut fake = Fake::new(vec![redirect("1.10.0"), Ok(String::new())]);
        fake.script_ok = Ok(false);
        let (status, out) = go("1.9.0", Platform::Linux, &fake, "y\n");
        assert_eq!(status, 1);
        assert!(out.ends_with("The installation script failed. affe was not updated.\n"));
        assert!(*fake.removed.borrow());
    }

    #[test]
    fn missing_sh_is_a_failure() {
        let mut fake = Fake::new(vec![redirect("1.10.0"), Ok(String::new())]);
        fake.script_ok = Err(not_found());
        let (status, out) = go("1.9.0", Platform::Linux, &fake, "y\n");
        assert_eq!(status, 1);
        assert!(out.contains("Update failed with the following error:"));
        assert!(*fake.removed.borrow());
    }

    #[test]
    fn failing_download_of_the_script_is_a_failure() {
        let fake = Fake::new(vec![
            redirect("1.10.0"),
            Err(io::Error::other("curl failed: 22")),
        ]);
        let (status, out) = go("1.9.0", Platform::Linux, &fake, "y\n");
        assert_eq!(status, 1);
        assert!(out.contains("curl failed: 22"));
        assert!(out.ends_with("Please try again later and visit https://affe.sh.\n"));
        assert_eq!(fake.calls().len(), 2, "the script is not run");
        assert!(*fake.removed.borrow());
    }

    #[test]
    fn redirect_that_is_no_version_falls_back_to_the_api() {
        let fake = Fake::new(vec![
            Ok(format!("{REPO_URL}/releases")),
            Ok("{\"tag_name\": \"2.0.0\"}".to_string()),
        ]);
        let (status, out) = go("2.0.0", Platform::Linux, &fake, "");
        assert_eq!(status, 0);
        assert_eq!(
            out,
            "Could not fetch latest version from GitHub, trying fallback method.\n\
             You already have the latest version (2.0.0).\n"
        );
        let calls = fake.calls();
        assert_eq!(calls[1], format!("curl -fsSL --max-time 10 {API_URL}"));
    }

    #[test]
    fn no_version_anywhere_is_the_rate_limit_message() {
        let fake = Fake::new(vec![
            Ok(String::new()),
            Ok("{\"message\": \"API rate limit exceeded\"}".to_string()),
        ]);
        let (status, out) = go("1.0.0", Platform::Linux, &fake, "");
        assert_eq!(status, 1);
        assert!(out.ends_with(
            "Could not fetch latest version due to GitHub API rate limits, try again later.\n"
        ));
    }

    #[test]
    fn missing_curl_is_an_update_failure() {
        let fake = Fake::new(vec![Err(not_found())]);
        let (status, out) = go("1.0.0", Platform::Linux, &fake, "");
        assert_eq!(status, 1);
        assert_eq!(
            out,
            "Update failed with the following error:\n\nNo such file or directory\n\n\
             Please try again later and visit https://affe.sh.\n"
        );
    }

    #[test]
    fn failing_api_fallback_is_an_update_failure() {
        let fake = Fake::new(vec![
            Ok(String::new()),
            Err(io::Error::other("curl failed: 22")),
        ]);
        let (status, out) = go("1.0.0", Platform::Linux, &fake, "");
        assert_eq!(status, 1);
        assert!(out.contains("curl failed: 22"));
    }

    #[test]
    fn system_temp_dir_is_private_and_removable() {
        let system = SystemProcesses;
        let dir = system.make_temp_dir().unwrap();
        assert!(dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        system.remove_dir(&dir);
        assert!(!dir.exists());
    }

    #[test]
    fn system_capture_reports_failure_and_missing_programs() {
        let system = SystemProcesses;
        assert!(system.capture("affe-no-such-program-xyz", &[]).is_err());
        assert_eq!(system.capture("sh", &["-c", "printf hi"]).unwrap(), b"hi");
        assert!(system.capture("sh", &["-c", "exit 3"]).is_err());
    }
}
