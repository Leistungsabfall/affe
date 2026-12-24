//! The startup check for the clipboard tools (`check_for_clipboard_manager` of
//! `149165e:src/util/common.py`, Requirement 37.5).
//!
//! On Linux a Wayland session needs `wl-copy` and `wl-paste`, an X11 session needs `xclip`. If
//! one is missing, Affe prints [`hint`] and exits with status 1, unless the check is bypassed with
//! `--headless` or a non-empty `AFFE_HEADLESS` (see [`is_enabled`]). The decision is a pure
//! function of the platform, the session type and a `which` predicate, so it is tested without
//! touching the environment.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::Platform;

/// The outcome of [`check_for_clipboard_manager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardCheck {
    /// Nothing to complain about.
    Ok,
    /// A required tool is missing; `package` is what the hint tells the user to install.
    Missing { package: &'static str },
}

/// Whether the check runs at all: only on Linux, and not with `--headless` or a non-empty
/// `AFFE_HEADLESS` (Python tests `os.getenv('AFFE_HEADLESS')` for truthiness).
pub fn is_enabled(platform: Platform, headless_flag: bool, affe_headless: Option<&str>) -> bool {
    platform == Platform::Linux && !headless_flag && affe_headless.is_none_or(str::is_empty)
}

/// Checks the tools needed for the session type. `which` tells whether an executable is on the
/// `PATH`. No session type, or `tty`, needs nothing; so does any other platform than Linux or any
/// other session type.
pub fn check_for_clipboard_manager(
    platform: Platform,
    session_type: Option<&str>,
    which: impl Fn(&str) -> bool,
) -> ClipboardCheck {
    if platform != Platform::Linux {
        return ClipboardCheck::Ok;
    }
    match session_type {
        None | Some("" | "tty") => ClipboardCheck::Ok,
        Some("wayland") => {
            if which("wl-copy") && which("wl-paste") {
                ClipboardCheck::Ok
            } else {
                ClipboardCheck::Missing {
                    package: "wl-clipboard",
                }
            }
        }
        Some("x11" | "xorg") => {
            if which("xclip") {
                ClipboardCheck::Ok
            } else {
                ClipboardCheck::Missing { package: "xclip" }
            }
        }
        Some(_) => ClipboardCheck::Ok,
    }
}

/// The text Affe prints (to stdout, like Python) before it exits with status 1.
pub fn hint(package: &str) -> String {
    format!(
        "{package} is needed for system-wide clipboard support.\n\
         Please install it using your package manager.\n\
         \n\
         If you're on a headless system you can bypass this check temporarily by running:\n\
         \n\
         \x20   affe --headless <file>\n\
         \n\
         You can also add the following line to your shell profile file (e.g. ~/.profile or ~/.zprofile) to bypass this check permanently:\n\
         \n\
         \x20   export AFFE_HEADLESS=1\n\
         \n"
    )
}

/// `shutil.which`: whether an executable file called `name` exists in one of the directories of
/// the `path` list (the value of `PATH`). Empty entries are skipped.
pub fn which_in(name: &str, path: &std::ffi::OsStr) -> bool {
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .any(|dir| is_executable_file(&dir.join(name)))
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::testutil::TempDir;
    use std::ffi::OsString;

    const MISSING_WL: ClipboardCheck = ClipboardCheck::Missing {
        package: "wl-clipboard",
    };
    const MISSING_XCLIP: ClipboardCheck = ClipboardCheck::Missing { package: "xclip" };

    fn check(platform: Platform, session: Option<&str>, available: &[&str]) -> ClipboardCheck {
        check_for_clipboard_manager(platform, session, |tool| available.contains(&tool))
    }

    #[test]
    fn no_session_or_tty_needs_nothing() {
        for session in [None, Some(""), Some("tty")] {
            assert_eq!(check(Platform::Linux, session, &[]), ClipboardCheck::Ok);
        }
    }

    #[test]
    fn wayland_needs_wl_copy_and_wl_paste() {
        let wayland = Some("wayland");
        assert_eq!(
            check(Platform::Linux, wayland, &["wl-copy", "wl-paste"]),
            ClipboardCheck::Ok
        );
        assert_eq!(check(Platform::Linux, wayland, &[]), MISSING_WL);
        assert_eq!(check(Platform::Linux, wayland, &["wl-copy"]), MISSING_WL);
        assert_eq!(check(Platform::Linux, wayland, &["wl-paste"]), MISSING_WL);
        // xclip does not help on Wayland.
        assert_eq!(check(Platform::Linux, wayland, &["xclip"]), MISSING_WL);
    }

    #[test]
    fn x11_and_xorg_need_xclip() {
        for session in [Some("x11"), Some("xorg")] {
            assert_eq!(
                check(Platform::Linux, session, &["xclip"]),
                ClipboardCheck::Ok
            );
            assert_eq!(check(Platform::Linux, session, &[]), MISSING_XCLIP);
            assert_eq!(
                check(Platform::Linux, session, &["wl-copy", "wl-paste"]),
                MISSING_XCLIP
            );
        }
    }

    #[test]
    fn unknown_sessions_and_other_platforms_need_nothing() {
        assert_eq!(check(Platform::Linux, Some("mir"), &[]), ClipboardCheck::Ok);
        for platform in [Platform::MacOs, Platform::Other] {
            assert_eq!(check(platform, Some("wayland"), &[]), ClipboardCheck::Ok);
            assert_eq!(check(platform, Some("x11"), &[]), ClipboardCheck::Ok);
        }
    }

    #[test]
    fn the_check_is_linux_only_and_bypassed_by_headless() {
        assert!(is_enabled(Platform::Linux, false, None));
        assert!(is_enabled(Platform::Linux, false, Some("")));
        assert!(!is_enabled(Platform::Linux, true, None));
        assert!(!is_enabled(Platform::Linux, false, Some("1")));
        assert!(!is_enabled(Platform::MacOs, false, None));
        assert!(!is_enabled(Platform::Other, false, None));
    }

    #[test]
    fn hint_text_is_the_python_text() {
        let expected = "xclip is needed for system-wide clipboard support.\n\
Please install it using your package manager.\n\
\n\
If you're on a headless system you can bypass this check temporarily by running:\n\
\n\
\x20   affe --headless <file>\n\
\n\
You can also add the following line to your shell profile file (e.g. ~/.profile or ~/.zprofile) to bypass this check permanently:\n\
\n\
\x20   export AFFE_HEADLESS=1\n\
\n";
        assert_eq!(hint("xclip"), expected);
        assert!(hint("wl-clipboard").starts_with("wl-clipboard is needed"));
    }

    #[test]
    fn which_finds_executables_on_the_path_only() {
        let dir = TempDir::new();
        let other = TempDir::new();
        let tool = dir.join("mytool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let data = dir.join("data");
        std::fs::write(&data, "x").unwrap();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::create_dir(dir.join("adir")).unwrap();

        let path: OsString = std::env::join_paths([other.path(), dir.path()]).unwrap();
        assert!(which_in("mytool", &path));
        assert!(!which_in("data", &path), "not executable");
        assert!(!which_in("adir", &path), "a directory");
        assert!(!which_in("nothere", &path));
        assert!(!which_in("mytool", std::ffi::OsStr::new("")));
    }
}
