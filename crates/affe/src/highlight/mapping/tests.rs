//! Port of `149165e:test/test_lexer_helper.py`, adjusted to the bat syntax set: the expectations are
//! syntax *names* of the embedded set. Where the design intentionally differs from the Python
//! editor, the case says so and names the design row ("design row N" = N-th row of the
//! suffix table in the design's "Syntax mapping table").

use proptest::prelude::*;

use syntect::parsing::SyntaxSetBuilder;

use super::*;
use crate::highlight::assets::syntaxes;

fn name_of(path: &str, text: &str) -> String {
    select_syntax_for_text(syntaxes(), path, text).name.clone()
}

/// Asserts that every path maps to `expected` for the given text.
#[track_caller]
fn assert_all(paths: &[&str], text: &str, expected: &str) {
    for path in paths {
        assert_eq!(
            name_of(path, text),
            expected,
            "path {path:?}, text {text:?}"
        );
    }
}

#[test]
fn every_syntax_name_of_the_table_exists_in_the_set() {
    let set = syntaxes();
    for name in mapped_syntax_names() {
        assert!(
            set.find_syntax_by_name(name).is_some(),
            "syntax {name:?} is not in the embedded set"
        );
    }
    assert!(set.find_syntax_by_name(TEXT_WITH_COMMENT).unwrap().hidden);
}

#[test]
fn a_missing_syntax_name_falls_back_to_plain_text() {
    // A set that only contains Plain Text: nothing named by the table exists in it.
    let mut builder = SyntaxSetBuilder::new();
    builder.add_plain_text_syntax();
    let empty = builder.build();
    for path in [
        "a.py",
        "requirements.txt",
        "local.conf",
        "Makefile",
        "x.service",
    ] {
        let syntax = select_syntax(&empty, path, "", || false);
        assert_eq!(syntax.name, "Plain Text", "{path}");
    }
}

// --- test_guess_lexer_by_file_content: content guessing is DROPPED (Requirement 1.6) ---------

#[test]
fn content_is_not_guessed() {
    // Python: `#include <stdio.h>` -> C and `<html></html>` -> XML. The design drops content
    // scoring: only syntect's first-line rules remain.
    assert_eq!(name_of("", "#include <stdio.h>"), "Plain Text");
    assert_eq!(name_of("foo", "x\n<html></html>\n"), "Plain Text");
    // `<html>` on the *first line* is matched by the first-line rule of bat's Svelte syntax
    // (`(?i)<(!DOCTYPE\s*)?html`), i.e. syntect's built-in detection (Requirement 1.5). The
    // result is not XML, which Python's content guessing returned.
    assert_eq!(name_of("foo", "<html></html>"), "Svelte");
    assert_eq!(name_of("", ""), "Plain Text");
    assert_eq!(name_of("foo", "import sys\nprint(sys)\n"), "Plain Text");
}

#[test]
fn first_line_detection_covers_shebangs_xml_and_modelines() {
    assert_eq!(
        name_of("script", "#!/usr/bin/env python\nprint(1)\n"),
        "Python"
    );
    assert_eq!(name_of("script", "#!/usr/bin/python3\n"), "Python");
    assert_eq!(name_of("script", "#!/bin/bash\necho\n"), BASH);
    assert_eq!(name_of("script", "#!/usr/bin/perl -w\n"), "Perl");
    assert_eq!(name_of("data", "<?xml version=\"1.0\"?>\n<a/>\n"), "XML");
    // Emacs-style modelines (editorconfig patterns of the syntaxes).
    assert_eq!(name_of("notes", "# -*- perl -*-\n"), "Perl");
    assert_eq!(name_of("notes", "/* -*- C -*- */\n"), "C");
}

#[test]
fn only_the_first_line_is_used_for_detection() {
    assert_eq!(name_of("script", "echo hi\n#!/bin/bash\n"), "Plain Text");
    assert_eq!(name_of("script", "\n#!/usr/bin/env python\n"), "Plain Text");
    // The first line is the text before the first newline, also without a trailing newline.
    assert_eq!(first_line("a\nb"), "a");
    assert_eq!(first_line("ab"), "ab");
    assert_eq!(first_line(""), "");
}

#[test]
fn file_name_has_priority_over_first_line() {
    // test_filename_has_priority_over_content
    assert_eq!(name_of("script.sh", "import sys\nprint(sys)"), BASH);
    assert_eq!(name_of("main.py", "#include <stdio.h>"), "Python");
    assert_eq!(name_of("main.py", "#!/bin/bash\n"), "Python");
}

// --- shell, config, systemd -------------------------------------------------------------------

#[test]
fn shell_files() {
    assert_all(
        &[
            ".bashrc",
            "/home/foo/profile",
            "bash.bashrc",
            "script.sh",
            "execute.bash",
            "run.zsh",
        ],
        "",
        BASH,
    );
}

#[test]
fn ksh_extension_is_not_known_to_the_bat_bash_syntax() {
    // Python mapped `start.ksh` to Bash. The design table has no `.ksh` row and bat's Bash syntax
    // does not list the extension, so only a `#!/bin/ksh` first line finds it.
    assert_eq!(name_of("start.ksh", ""), "Plain Text");
    assert_eq!(name_of("start.ksh", "#!/bin/ksh\n"), BASH);
}

#[test]
fn config_files() {
    assert_all(
        &["network/interfaces", "partition.uuu", "foobar.uuu"],
        "",
        BASH,
    );
    // Differs from Python (Bash): design row `hosts`.
    assert_eq!(name_of("/etc/hosts", ""), "Hosts File");
    assert_eq!(name_of("/etc/passwd", ""), "passwd");
    assert_eq!(name_of("/etc/group", ""), "group");
    assert_eq!(name_of("/etc/shadow", ""), TEXT_WITH_COMMENT);
    assert_all(&["configure.ac", "aclocal.m4"], "", BASH);
}

#[test]
fn systemd_files() {
    // Python: Systemd lexer. bat has no systemd syntax: unit extensions use INI, the closest
    // existing syntax (see `SYSTEMD_EXTENSIONS`).
    assert_all(
        &[
            "/etc/systemd/system/foo.service",
            "bar.target",
            "x.socket",
            "y.timer",
            "z.mount",
        ],
        "",
        INI,
    );
    // The alias is only a fallback behind the table and syntect's lookup.
    assert_eq!(name_of("foo.service.log", ""), "log");
}

// --- yocto ------------------------------------------------------------------------------------

#[test]
fn yocto_files_without_sections_are_bash() {
    assert_all(
        &[
            "local.conf",
            "local.conf.sample",
            "affe_git.bb",
            "recipes-fixes/htop/htop.bbappend",
            "common.bbclass",
            "kernel.inc",
        ],
        "",
        BASH,
    );
}

#[test]
fn yocto_config_with_ini_section_is_ini() {
    let text = "\n\n# some\n; random\n    noise\n[section]\n    key=value";
    assert_eq!(name_of("local.conf", text), INI);
    assert_eq!(name_of("kernel.inc", "  [x]  \n"), INI);
}

#[test]
fn yocto_config_without_ini_section_is_bash() {
    let text = "LCONF_VERSION = \"6\"\n\nBBPATH = \"${TOPDIR}\"";
    assert_eq!(name_of("local.conf", text), BASH);
    // Brackets that do not span the whole trimmed line are no section.
    assert_eq!(name_of("local.conf", "A = [1]\n[x] y\nz [x]\n[\n]\n"), BASH);
}

#[test]
fn yocto_endings_are_case_sensitive() {
    // `.CONF` is not a Yocto ending; it is caught by the case-insensitive `.conf` table row.
    assert_eq!(name_of("LOCAL.CONF", "[a]\n"), TEXT_WITH_COMMENT);
}

#[test]
fn yocto_blacklist() {
    assert_eq!(name_of("resolv.conf", "[a]\n"), "resolv"); // design row `resolv.conf` (Python: TWC)
    assert_eq!(name_of("/etc/cntlm.conf", "[a]\n"), TEXT_WITH_COMMENT);
    assert_eq!(name_of(".tmux.conf", "[a]\n"), TEXT_WITH_COMMENT);
    assert_eq!(name_of("keybindings.tmux", ""), TEXT_WITH_COMMENT);
}

// --- Markdown, git, ssh, text-with-comment ----------------------------------------------------

#[test]
fn readme_files() {
    assert_all(
        &[
            "readme",
            "project/README",
            "readme.md",
            "README.md",
            "project/README.MD",
        ],
        "",
        "Markdown",
    );
}

#[test]
fn gitconfig_files() {
    // Python: INI. Design row `gitconfig` -> Git Config.
    assert_all(
        &["~/.gitconfig", "/etc/gitconfig", ".gitconfig"],
        "",
        "Git Config",
    );
}

#[test]
fn git_text_files() {
    // Python: TextWithComment for all of them. Design rows: `gitignore`, `commit_editmsg`,
    // `merge_msg`, `git-rebase-todo`, `fstab`.
    assert_all(
        &["git/COMMIT_EDITMSG", "COMMIT_EDITMSG", "MERGE_MSG"],
        "",
        "Git Commit",
    );
    assert_eq!(name_of("gitignore", ""), "Git Ignore");
    assert_eq!(name_of(".gitignore", ""), "Git Ignore");
    assert_eq!(name_of(".gitattributes", ""), "Git Attributes");
    assert_eq!(name_of("git-rebase-todo", ""), "Git Rebase Todo");
    assert_eq!(name_of("/etc/fstab", ""), "fstab");
}

#[test]
fn ssh_config_files() {
    // Python: TextWithComment. Design rows `ssh_config`, `sshd_config`, `/.ssh/config` (and
    // `.ssh/config`) -> vendored/bat SSH syntaxes; a plain `config` stays TextWithComment.
    assert_eq!(name_of("ssh_config", ""), "SSH Config");
    assert_eq!(name_of("/etc/ssh/ssh_config", ""), "SSH Config");
    assert_eq!(name_of("sshd_config", ""), "SSHD Config");
    assert_eq!(name_of(".ssh/config", ""), "SSH Config");
    assert_eq!(name_of("/home/me/.ssh/config", ""), "SSH Config");
    assert_eq!(name_of("~/.ssh/config", ""), "SSH Config");
    assert_eq!(name_of("project/config", ""), TEXT_WITH_COMMENT);
    assert_eq!(name_of("/home/me/.ssh/CONFIG", ""), "SSH Config");
}

#[test]
fn netrc_files() {
    assert_all(&[".netrc", "~/.netrc", "_netrc"], "", TEXT_WITH_COMMENT);
}

#[test]
fn env_files() {
    // Python: Bash. Design row `.env` -> DotENV.
    assert_eq!(name_of(".env", ""), "DotENV");
}

#[test]
fn cargo_lock_and_npmrc() {
    // Python: INI for both. Design row `Cargo.lock` -> TOML; `.npmrc` stays INI.
    assert_eq!(name_of("Cargo.lock", ""), "TOML");
    assert_eq!(name_of("cargo.lock", ""), "TOML");
    assert_eq!(name_of(".npmrc", ""), INI);
}

// --- build systems, languages, text -----------------------------------------------------------

#[test]
fn jenkins_files() {
    assert_all(
        &[
            "project/jenkinsfile",
            "JENKINSFILE",
            "/project/GlobalJenkinsfile",
            "Jenkinsfile",
        ],
        "",
        "Groovy",
    );
}

#[test]
fn make_files() {
    assert_eq!(name_of("Makefile", ""), "Makefile");
    assert_eq!(name_of("Makefile.in", ""), "Makefile");
    assert_eq!(name_of("Makefile.am", ""), "Makefile");
    // Python: Makefile lexer. Design row `build.ninja` -> Ninja.
    assert_eq!(name_of("build.ninja", ""), "Ninja");
}

#[test]
fn requirements_txt_files() {
    // Python: TextWithComment. Design rule 1 -> Requirements.txt.
    assert_all(
        &[
            "requirements.txt",
            "example-requirements.txt",
            "requirements-dev.txt",
        ],
        "",
        REQUIREMENTS_TXT,
    );
    // Case-sensitive, and the ending must be `.txt`.
    assert_eq!(name_of("Requirements.txt", ""), "Plain Text");
    assert_eq!(name_of("requirements.in", ""), REQUIREMENTS_TXT); // syntect extension lookup
    assert_eq!(name_of("requirements.md", ""), "Markdown"); // not `.txt`: falls through
}

#[test]
fn cmake_files() {
    assert_all(&["CMakeLists.txt", "util.cmake"], "", "CMake");
}

#[test]
fn text_files() {
    for text in ["", "123: foo\n"] {
        assert_all(
            &[
                "readme.txt",
                "license.text",
                "LICENSE",
                "CHANGELOG",
                "CHANGES",
                "AUTHORS",
            ],
            text,
            "Plain Text",
        );
        // Python: Text lexer for all of these. Design rows `syslog` and `.log` -> bat's syslog
        // and log syntaxes.
        assert_all(
            &["syslog.log", "warnings.log", "CMakeOutput.log"],
            text,
            "log",
        );
        assert_eq!(name_of("syslog", text), "syslog");
    }
}

#[test]
fn perl_files() {
    assert_all(&["Markdown.pl", "script.perl"], "", "Perl");
}

#[test]
fn c_files() {
    assert_all(
        &["main.c", "util.h", "config.h.in", "foo.c.in", "MAIN.C"],
        "",
        "C",
    );
}

#[test]
fn robot_framework_files() {
    // Found by syntect's extension lookup (rule 4).
    assert_all(&["test.robot", "foobar.robot"], "", "Robot Framework");
}

#[test]
fn resource_files() {
    for text in [
        "from foo import bar\n",
        "# comment\n*** MySection ***\n",
        "Library foo\n| | start | executable\n",
    ] {
        assert_eq!(
            name_of("common.resource", text),
            "Robot Framework",
            "{text:?}"
        );
    }
}

#[test]
fn clang_format_and_kustomization_files() {
    assert_all(
        &[
            ".clang-format",
            "_clang-format",
            "clang-format",
            "kustomization.yaml",
            "kustomization.yml",
            "kustomization",
        ],
        "",
        "YAML",
    );
}

#[test]
fn plantuml_files() {
    assert_all(
        &["diagram.pu", "class.puml", "sequence_diagram.plantuml"],
        "",
        "Objective-C",
    );
}

#[test]
fn spec_files() {
    assert_eq!(name_of("lightimer.spec", ""), "Python");
}

#[test]
fn syntect_lookup_finds_everything_else() {
    assert_eq!(name_of("main.rs", ""), "Rust");
    assert_eq!(name_of("main.py", ""), "Python");
    assert_eq!(name_of("data.json", ""), "JSON");
    assert_eq!(name_of("Dockerfile", ""), "Dockerfile");
    assert_eq!(name_of("page.html", ""), "HTML");
    assert_eq!(name_of("unknown.zzz", ""), "Plain Text");
    assert_eq!(name_of("noextension", ""), "Plain Text");
}

#[test]
fn suffix_rules_work_on_the_whole_path_string_like_python() {
    // `profile` matches `.bash_profile`, `config` matches anything ending in `config`.
    assert_eq!(name_of("/home/me/.bash_profile", ""), BASH);
    assert_eq!(name_of("pyproject.config", ""), TEXT_WITH_COMMENT);
    // `requirements` anywhere in the path counts (Python: `'requirements' in filename`).
    assert_eq!(name_of("/srv/requirements/notes.txt", ""), REQUIREMENTS_TXT);
}

// --- properties 28 and 29 ---------------------------------------------------------------------

proptest! {
    /// **Validates: Requirements 5.1, 5.2, 5.3, 5.4**
    ///
    /// Property 28: the mapping is total (never panics) and deterministic.
    #[test]
    fn mapping_is_total_and_deterministic(path in "\\PC{0,40}", first in "\\PC{0,40}") {
        let set = syntaxes();
        let a = select_syntax(set, &path, &first, || false);
        let b = select_syntax(set, &path, &first, || false);
        prop_assert_eq!(&a.name, &b.name);
    }

    /// **Validates: Requirements 5.2**
    ///
    /// Property 29: for Yocto file names the result is INI exactly when a trimmed line is `[...]`.
    #[test]
    fn yocto_content_check_selects_ini_exactly_with_a_section_line(
        stem in "[a-z0-9_/-]{0,12}",
        ending in prop::sample::select(YOCTO_ENDINGS),
        lines in prop::collection::vec(
            prop::sample::select(vec!["[a]", "  [b]  ", "[c", "d]", "k=v", "", "# [e]", "[]"]),
            0..6,
        ),
    ) {
        let path = format!("{stem}{ending}");
        prop_assume!(!YOCTO_BLACKLIST.iter().any(|b| path.ends_with(b)));
        let text = lines.join("\n");
        let expect_ini = lines.iter().any(|l| {
            let t = l.trim();
            t.starts_with('[') && t.ends_with(']')
        });
        let expected = if expect_ini { INI } else { BASH };
        prop_assert_eq!(name_of(&path, &text), expected);
    }
}
