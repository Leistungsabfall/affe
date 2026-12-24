//! Syntax selection (Requirement 5; "Syntax mapping table" of the design, a port of
//! `149165e:src/util/lexer_helper.py`).
//!
//! Rules are evaluated in this order, the first match wins:
//!
//! 1. `requirements*.txt` (case-sensitive) → Requirements.txt
//! 2. Yocto endings (case-sensitive), minus the blacklist → INI if a `[section]` line exists, else Bash
//! 3. the ordered, case-insensitive suffix table ([`SUFFIX_TABLE`])
//! 4. syntect's file-name and extension lookup (plus the systemd unit aliases, see
//!    [`SYSTEMD_EXTENSIONS`])
//! 5. syntect's first-line detection (shebang, `<?xml`, modelines) on the first line only
//! 6. Plain Text
//!
//! Like the Python helper, the rules look at the path *as given* (`ends_with` on the whole path
//! string, `contains` for `requirements`), not just at the last component.
//!
//! A syntax name that is missing from the set falls back to Plain Text instead of panicking;
//! the tests assert that every name the table uses exists in the embedded set.

use std::path::Path;

use syntect::parsing::{SyntaxReference, SyntaxSet};

// Syntax names as they appear in the embedded set (two-face's bat set + `syntaxes/`).
pub const BASH: &str = "Bourne Again Shell (bash)";
pub const INI: &str = "INI";
pub const REQUIREMENTS_TXT: &str = "Requirements.txt";
pub const TEXT_WITH_COMMENT: &str = "TextWithComment";
pub const PLAIN_TEXT: &str = "Plain Text";

/// Rule 3 of the design: `(suffixes, syntax name)`, compared case-insensitively with
/// `ends_with` on the whole lower-cased path. Order matters (first match wins).
pub const SUFFIX_TABLE: &[(&[&str], &str)] = &[
    (&["group"], "group"),
    (&["passwd"], "passwd"),
    (&["shadow"], TEXT_WITH_COMMENT),
    (&["hosts"], "Hosts File"),
    (
        &["bashrc", "profile", "interfaces", ".uuu", ".ac", ".m4"],
        BASH,
    ),
    (&[".env"], "DotENV"),
    (&[".c", ".h", ".c.in", ".h.in"], "C"),
    (&["gitconfig"], "Git Config"),
    (&["Cargo.lock"], "TOML"),
    (&[".npmrc"], INI),
    (&["ssh_config", "/.ssh/config", ".ssh/config"], "SSH Config"),
    (&["sshd_config"], "SSHD Config"),
    (&["gitignore"], "Git Ignore"),
    (&["gitattributes"], "Git Attributes"),
    (&["commit_editmsg", "merge_msg"], "Git Commit"),
    (&["git-rebase-todo"], "Git Rebase Todo"),
    (&["fstab"], "fstab"),
    (&["resolv.conf"], "resolv"),
    (
        &["config", ".netrc", "_netrc", ".tmux", ".conf"],
        TEXT_WITH_COMMENT,
    ),
    (&["readme", "readme.md"], "Markdown"),
    (&["jenkinsfile"], "Groovy"),
    (&["Makefile", "Makefile.in", "Makefile.am"], "Makefile"),
    (&["build.ninja"], "Ninja"),
    (&["cmakelists.txt", ".cmake"], "CMake"),
    (&["syslog"], "syslog"),
    (&[".log"], "log"),
    (
        &[
            ".txt",
            ".text",
            "license",
            "changelog",
            "changes",
            "authors",
        ],
        PLAIN_TEXT,
    ),
    (&[".pl", ".perl"], "Perl"),
    (
        &[
            "clang-format",
            "kustomization.yaml",
            "kustomization.yml",
            "kustomization",
        ],
        "YAML",
    ),
    // Kept hack of the Python editor: there is no PlantUML syntax.
    (&[".pu", ".puml", ".plantuml"], "Objective-C"),
    (&[".spec"], "Python"),
    (&[".resource"], "Robot Framework"),
];

/// Rule 2 of the design: Yocto-style endings (case-sensitive).
const YOCTO_ENDINGS: &[&str] = &[
    ".conf",
    ".conf.sample",
    ".bb",
    ".bbappend",
    ".bbclass",
    ".inc",
];
/// Endings excluded from rule 2 (case-sensitive).
const YOCTO_BLACKLIST: &[&str] = &["resolv.conf", "cntlm.conf", ".tmux.conf"];

/// Extensions of systemd unit files. Neither bat nor two-face has a systemd syntax (see
/// `syntaxes/README.md`), so units are shown with the closest existing syntax, INI. This is applied
/// where the design expects syntect's lookup to find the systemd syntax: after a failed
/// name/extension lookup.
const SYSTEMD_EXTENSIONS: &[&str] = &[
    "service",
    "socket",
    "target",
    "timer",
    "mount",
    "automount",
    "swap",
    "slice",
    "scope",
];

/// `true` if any line, trimmed, looks like an INI section header: `[...]` (the Yocto check).
pub fn has_ini_section(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        line.starts_with('[') && line.ends_with(']')
    })
}

/// The first line of `text` without its line terminator (what first-line detection sees).
pub fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or("")
}

/// Looks up a syntax by name; `None` if the set does not contain it.
fn by_name<'a>(set: &'a SyntaxSet, name: &str) -> Option<&'a SyntaxReference> {
    set.find_syntax_by_name(name)
}

/// Selects the syntax for a file (the whole design table).
///
/// `path` is the path as given on the command line (or the current path of the buffer),
/// `first_line` the first line of the text, and `has_ini_section` is only called for the Yocto
/// endings (it scans the whole text, so it must not run for other files).
pub fn select_syntax<'a>(
    set: &'a SyntaxSet,
    path: &str,
    first_line: &str,
    has_ini_section: impl FnOnce() -> bool,
) -> &'a SyntaxReference {
    let plain = set.find_syntax_plain_text();
    let named = |name: &str| by_name(set, name).unwrap_or(plain);

    // 1. requirements*.txt
    if path.contains("requirements") && path.ends_with(".txt") {
        return named(REQUIREMENTS_TXT);
    }

    // 2. Yocto endings
    if YOCTO_ENDINGS.iter().any(|e| path.ends_with(e))
        && !YOCTO_BLACKLIST.iter().any(|e| path.ends_with(e))
    {
        return named(if has_ini_section() { INI } else { BASH });
    }

    // 3. the ordered suffix table
    let lower = path.to_lowercase();
    for (suffixes, name) in SUFFIX_TABLE {
        if suffixes
            .iter()
            .any(|suffix| lower.ends_with(&suffix.to_lowercase()))
        {
            return named(name);
        }
    }

    // 4. syntect's file name / extension lookup
    let p = Path::new(path);
    let file_name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let extension = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    if let Some(syntax) = set
        .find_syntax_by_extension(file_name)
        .or_else(|| set.find_syntax_by_extension(extension))
    {
        return syntax;
    }
    if SYSTEMD_EXTENSIONS
        .iter()
        .any(|e| e.eq_ignore_ascii_case(extension))
    {
        return named(INI);
    }

    // 5. first-line detection (only the first line, never the whole content)
    if let Some(syntax) = set.find_syntax_by_first_line(first_line) {
        return syntax;
    }

    // 6. Plain Text
    plain
}

/// [`select_syntax`] for a complete text (the INI check scans `text`).
pub fn select_syntax_for_text<'a>(
    set: &'a SyntaxSet,
    path: &str,
    text: &str,
) -> &'a SyntaxReference {
    select_syntax(set, path, first_line(text), || has_ini_section(text))
}

/// Every syntax name the table can select (for the test that checks the set contains them).
#[cfg(test)]
pub fn mapped_syntax_names() -> impl Iterator<Item = &'static str> {
    SUFFIX_TABLE.iter().map(|(_, name)| *name).chain([
        BASH,
        INI,
        REQUIREMENTS_TXT,
        TEXT_WITH_COMMENT,
        PLAIN_TEXT,
    ])
}

#[cfg(test)]
mod tests;
