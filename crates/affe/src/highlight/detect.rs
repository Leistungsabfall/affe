//! When the syntax of the open file is detected again (Requirement 42.3), and how.
//!
//! The Python editor re-ran lexer detection on a timer but only when the file name or the text
//! changed, and only swapped the lexer when its class changed
//! (`149165e:test/test_update_lexer.py`). Here:
//!
//! * [`Redetector`] (UI thread, pure) decides *when*: on load and on save always, otherwise only
//!   if the path or the first line of the text differ from the last detection. The editor asks
//!   it after an edit only if that edit touched line 0, so typing is not compared against
//!   anything per keystroke.
//! * [`select`] (worker thread) decides *what*: [`select_syntax`](super::mapping::select_syntax)
//!   with the content-dependent INI check of the Yocto rule only when the request carries the
//!   text to scan, i.e. on load and save, never per keystroke; otherwise the previous answer of
//!   that check is reused.
//! * The engine only resets when the selected syntax is a different one
//!   ([`Engine::set_syntax`](super::engine::Engine::set_syntax) compares identity).

use std::path::{Path, PathBuf};

use igel::Rope;
use syntect::parsing::{SyntaxReference, SyntaxSet};

use super::mapping::select_syntax;

/// Why detection runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The file was opened or re-read.
    Load,
    /// The file was saved.
    Save,
    /// An edit touched the first line, or the path changed.
    Change,
}

/// Remembers what the last detection looked at.
#[derive(Debug, Default)]
pub struct Redetector {
    last: Option<(PathBuf, String)>,
}

impl Redetector {
    /// Whether `path` differs from the one of the last detection.
    pub fn path_changed(&self, path: &Path) -> bool {
        self.last.as_ref().is_some_and(|(p, _)| p != path)
    }

    /// Whether the syntax has to be detected again for a file at `path` whose text starts with
    /// `first_line`. Records the inputs when it says yes.
    pub fn needs_detection(&mut self, path: &Path, first_line: &str, trigger: Trigger) -> bool {
        let unchanged = self
            .last
            .as_ref()
            .is_some_and(|(p, line)| p == path && line == first_line);
        if unchanged && trigger == Trigger::Change {
            return false;
        }
        match &mut self.last {
            Some((p, line)) => {
                if p != path {
                    path.clone_into(p);
                }
                if line != first_line {
                    first_line.clone_into(line);
                }
            }
            None => self.last = Some((path.to_path_buf(), first_line.to_owned())),
        }
        true
    }
}

/// What the worker needs to select a syntax.
#[derive(Debug, Clone)]
pub struct DetectRequest {
    /// The path of the file as shown to the user.
    pub path: String,
    /// The first line of the text, without its terminator.
    pub first_line: String,
    /// The text, for the INI check of the Yocto rule: present on load and save only.
    pub scan: Option<Rope>,
}

/// `true` if some line of `rope`, trimmed, looks like `[section]`. Same rule as
/// [`has_ini_section`](super::mapping::has_ini_section), without building a `String` of the text.
pub fn rope_has_ini_section(rope: &Rope) -> bool {
    rope.lines().any(|line| {
        let line = line.to_string();
        let line = line.trim();
        line.starts_with('[') && line.ends_with(']')
    })
}

/// Selects the syntax for `request`. `last_ini` holds the result of the last INI scan and is
/// updated when the request has text to scan.
pub fn select<'a>(
    set: &'a SyntaxSet,
    request: &DetectRequest,
    last_ini: &mut bool,
) -> &'a SyntaxReference {
    select_syntax(set, &request.path, &request.first_line, || {
        if let Some(rope) = &request.scan {
            *last_ini = rope_has_ini_section(rope);
        }
        *last_ini
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::assets::syntaxes;
    use crate::highlight::mapping::{first_line, has_ini_section};

    /// Port of `149165e:test/test_update_lexer.py`: detection runs only if the file name or the first
    /// line changed, and the syntax changes accordingly.
    struct Detector {
        redetector: Redetector,
        calls: usize,
        current: &'static str,
    }

    impl Detector {
        fn run(&mut self, path: &str, text: &str, trigger: Trigger) {
            if self
                .redetector
                .needs_detection(Path::new(path), first_line(text), trigger)
            {
                self.calls += 1;
                let request = DetectRequest {
                    path: path.to_owned(),
                    first_line: first_line(text).to_owned(),
                    scan: matches!(trigger, Trigger::Load | Trigger::Save)
                        .then(|| Rope::from_str(text)),
                };
                self.current = &select(syntaxes(), &request, &mut false).name;
            }
        }
    }

    #[test]
    fn syntax_is_only_detected_if_file_name_or_first_line_changed() {
        let mut d = Detector {
            redetector: Redetector::default(),
            calls: 0,
            current: "",
        };
        let mut text = "#!/usr/bin/env python\n";
        d.run("script", text, Trigger::Load);
        assert_eq!(d.current, "Python");
        assert_eq!(d.calls, 1);

        // Nothing changed.
        d.run("script", text, Trigger::Change);
        assert_eq!(d.calls, 1);

        // The shebang changes.
        text = "#!/bin/bash\n";
        d.run("script", text, Trigger::Change);
        assert_eq!(d.calls, 2);
        assert_eq!(d.current, "Bourne Again Shell (bash)");

        // The file is renamed.
        d.run("script.py", text, Trigger::Change);
        assert_eq!(d.calls, 3);
        assert_eq!(d.current, "Python");

        // Still nothing new.
        d.run("script.py", text, Trigger::Change);
        assert_eq!(d.calls, 3);
    }

    #[test]
    fn load_and_save_always_detect() {
        let mut d = Detector {
            redetector: Redetector::default(),
            calls: 0,
            current: "",
        };
        d.run("a.py", "x = 1\n", Trigger::Load);
        d.run("a.py", "x = 1\n", Trigger::Save);
        d.run("a.py", "x = 1\n", Trigger::Save);
        assert_eq!(d.calls, 3);
        d.run("a.py", "x = 1\n", Trigger::Change);
        assert_eq!(d.calls, 3);
    }

    #[test]
    fn the_ini_scan_runs_only_when_the_request_has_text() {
        let set = syntaxes();
        let mut last_ini = false;
        let request = |text: Option<&str>| DetectRequest {
            path: "layer.conf".to_owned(),
            first_line: "x".to_owned(),
            scan: text.map(Rope::from_str),
        };
        // On load: the text has a section, so INI.
        let found = select(set, &request(Some("a = 1\n[section]\n")), &mut last_ini);
        assert_eq!(found.name, "INI");
        assert!(last_ini);
        // On a first-line change: no text, the earlier answer stands.
        assert_eq!(select(set, &request(None), &mut last_ini).name, "INI");
        // On the next save the text has no section any more: Bash.
        let found = select(set, &request(Some("a = 1\n")), &mut last_ini);
        assert_eq!(found.name, "Bourne Again Shell (bash)");
        assert!(!last_ini);
        // Non-Yocto files never look at the text.
        let mut request = request(None);
        request.path = "a.py".to_owned();
        assert_eq!(select(set, &request, &mut last_ini).name, "Python");
    }

    #[test]
    fn rope_ini_check_matches_the_string_check() {
        for text in [
            "",
            "a\n",
            "[x]",
            "  [x]  \n",
            "a\r\n[b]\r\n",
            "[a] b\n",
            "a [b]\n",
            "\n\n[\n",
        ] {
            assert_eq!(
                rope_has_ini_section(&Rope::from_str(text)),
                has_ini_section(text),
                "{text:?}"
            );
        }
    }
}
