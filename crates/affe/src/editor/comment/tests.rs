//! Tests of the comment toggle: the marker table (one check per extension of the design's
//! "Comment prefix table"), the cases of `test_handle_comment` in `149165e:test/test_handlers.py`, and a
//! regression test for every quirk fix of Requirement 10 that concerns comments.

use igel::TextBuffer;

use super::super::navigation::{Direction, shift_arrow};
use super::*;

// ---- comment_markers -------------------------------------------------------------------------

/// The rows of the design's table, written out independently of the implementation:
/// `(prefix, suffix, endings)`.
const DESIGN_TABLE: &[(&str, &str, &str)] = &[
    (
        "//",
        "",
        ".c .h .cpp .hpp .cc .hh .c++ .h++ .cp .cxx .hxx .ino .java .groovy .gradle .cs .go .php \
         .js .jsx .mjs .cjs .ts .tsx .rs .kt .kts .swift .scala .dart .zig .proto .plantuml \
         .puml .pu .scss .less .sass jenkinsfile",
    ),
    ("/*", "*/", ".css"),
    (
        "<!--",
        "-->",
        ".xml .html .htm .xhtml .launch .svg .xsl .xslt .xsd .md .markdown",
    ),
    ("%", "", ".tex .sty .cls .bib .aux .toc .ps .erl .hrl"),
    ("--", "", ".sql .lua .hs .elm .ada .adb .ads"),
    ("REM", "", ".bat .cmd"),
    (";", "", ".ahk .lisp .lsp .el .clj .cljs .scm .rkt"),
];

#[test]
fn every_extension_of_the_design_table_maps_to_its_row() {
    let mut checked = 0;
    for &(prefix, suffix, endings) in DESIGN_TABLE {
        for ending in endings.split_whitespace() {
            // A bare extension, a file name, a path with dots in directories, upper case.
            let paths = [
                ending.to_string(),
                format!("file{ending}"),
                format!("/some.dir/sub.d/name{ending}"),
                format!("NAME{}", ending.to_uppercase()),
            ];
            for path in paths {
                assert_eq!(comment_markers(&path), (prefix, suffix), "{path}");
            }
            checked += 1;
        }
    }
    // 39 + 1 + 11 + 9 + 7 + 2 + 8 extensions/names in the design.
    assert_eq!(checked, 77);
}

#[test]
fn unlisted_paths_use_hash() {
    for path in [
        "",
        ".py",
        "main.py",
        "notes.txt",
        "Makefile",
        "script.sh",
        "a.json",
        "a.yaml",
        "x.c.bak",
        "a.cpp~",
        "README",
        "style.css.map",
        "dir.c/file",
    ] {
        assert_eq!(comment_markers(path), ("#", ""), "{path}");
    }
}

#[test]
fn jenkinsfile_matches_by_file_name_suffix_in_any_case() {
    for path in [
        "Jenkinsfile",
        "ReleaseJenkinsFile",
        "ci/JENKINSFILE",
        "x.jenkinsfile",
    ] {
        assert_eq!(comment_markers(path), ("//", ""), "{path}");
    }
}

#[test]
fn rows_are_checked_in_order_and_the_first_match_wins() {
    // `.h` must not be shadowed by `.hs`/`.hrl`, `.cs` is not `.css`, `.ps` is `%` and not `.s`.
    assert_eq!(comment_markers("a.h"), ("//", ""));
    assert_eq!(comment_markers("a.hs"), ("--", ""));
    assert_eq!(comment_markers("a.hrl"), ("%", ""));
    assert_eq!(comment_markers("a.cs"), ("//", ""));
    assert_eq!(comment_markers("a.css"), ("/*", "*/"));
    assert_eq!(comment_markers("a.scss"), ("//", ""));
    assert_eq!(comment_markers("a.sass"), ("//", ""));
    assert_eq!(comment_markers("a.ps"), ("%", ""));
    assert_eq!(comment_markers("a.el"), (";", ""));
    assert_eq!(comment_markers("a.md"), ("<!--", "-->"));
}

#[test]
fn php_gets_slash_slash_without_a_suffix_requirement_10_1() {
    assert_eq!(comment_markers("index.php"), ("//", ""));
    let (prefix, suffix) = comment_markers("index.php");
    let mut buf = TextBuffer::new("echo 1;");
    toggle_comment(&mut buf, prefix, suffix);
    assert_eq!(buf.text(), "// echo 1;");
    toggle_comment(&mut buf, prefix, suffix);
    assert_eq!(buf.text(), "echo 1;");
}

// ---- toggle_comment --------------------------------------------------------------------------

use Direction::{Down, Up};

/// Runs the toggle for a file at `path` with the cursor at `cursor` after extending the selection
/// with `dirs`; returns the text, the cursor and whether a selection remains.
fn toggled(path: &str, text: &str, cursor: usize, dirs: &[Direction]) -> (String, usize, bool) {
    let mut buf = TextBuffer::new(text);
    buf.set_cursor(cursor);
    for &d in dirs {
        shift_arrow(&mut buf, d);
    }
    let (prefix, suffix) = comment_markers(path);
    toggle_comment(&mut buf, prefix, suffix);
    (buf.text(), buf.cursor(), buf.selection_anchor().is_some())
}

#[test]
fn single_line_cases_of_the_python_tests() {
    // (path, text, cursor, expected text, expected cursor): `test_handle_comment`
    let cases: &[(&str, &str, usize, &str, usize)] = &[
        (".py", "", 0, "# ", 2),
        (".tex", "", 0, "% ", 2),
        (".txt", "", 0, "# ", 2),
        (".cpp", "", 0, "// ", 3),
        (".h", "", 0, "// ", 3),
        (".py", "a", 0, "# a", 2),
        (".py", "a", 1, "# a", 2),
        (".c", "# a", 0, "// # a", 3),
        (".sh", "# a", 0, "a", 0),
        (".sh", "# a", 1, "a", 0),
        (".sh", "# a", 2, "a", 0),
        (".sh", "# a", 3, "a", 1),
        (".xml", "", 0, "<!--  -->", 5),
        (".html", "a", 0, "<!-- a -->", 5),
        (".cs", "a\nb", 0, "// a\nb", 5),
        (".cs", "a\nb", 1, "// a\nb", 5),
        (".cs", "a\nb", 2, "a\n// b", 5),
        (".foo", "a\n# b", 2, "a\nb", 2),
        (".foo", "a\n# b", 5, "a\nb", 3),
        (".foo", "    a", 0, "    # a", 6),
        (".foo", "    a", 1, "    # a", 6),
        (".foo", "    a", 2, "    # a", 6),
        (".foo", "    a", 3, "    # a", 6),
        (".foo", "    a", 4, "    # a", 6),
        (".foo", "    a", 5, "    # a", 6),
        (".foo", "    # a", 0, "    a", 4),
        (".foo", "    # a", 1, "    a", 4),
        (".foo", "    # a", 2, "    a", 4),
        (".foo", "    # a", 3, "    a", 4),
        (".foo", "    # a", 4, "    a", 4),
        (".foo", "    # a", 5, "    a", 4),
        (".foo", "    # a", 6, "    a", 4),
        (".foo", "    # a", 7, "    a", 5),
        (".foo", "    # a\n    # b", 0, "    a\n    # b", 6),
        (".foo", "    # a\n    # b", 8, "    # a\n    b", 12),
        (".py", "#a", 0, "a", 0),
        (".py", "#a", 1, "a", 0),
        (".py", "#a", 2, "a", 1),
        (".py", "#", 0, "", 0),
        (".py", "#", 1, "", 0),
        (".html", "<!-- a -->", 0, "a", 0),
        (".html", "<!--a-->", 0, "a", 0),
        (".groovy", "def a = 1", 0, "// def a = 1", 3),
        (
            "ReleaseJenkinsFile",
            "stages {\n  echo\n}",
            0,
            "// stages {\n  echo\n}",
            12,
        ),
        (
            "style.css",
            "#foobar { foo: bar; }",
            0,
            "/* #foobar { foo: bar; } */",
            3,
        ),
        ("start.bat", "foo\nbar", 0, "REM foo\nbar", 8),
        ("run.cmd", "foo", 0, "REM foo", 4),
        ("diagram.puml", "foo", 0, "// foo", 3),
        ("diagram.plantuml", "foo", 0, "// foo", 3),
        ("diagram.pu", "foo", 0, "// foo", 3),
        ("app.proto", "foo", 0, "// foo", 3),
        ("byobu.ahk", "foo", 0, "; foo", 2),
    ];
    for &(path, text, cursor, expected, expected_cursor) in cases {
        assert_eq!(
            toggled(path, text, cursor, &[]),
            (expected.to_string(), expected_cursor, false),
            "{path}: {text:?} at {cursor}"
        );
    }
}

#[test]
fn multi_line_cases_of_the_python_tests() {
    // (text, cursor, selection directions, expected text, expected cursor), path `.foo` (`#`)
    let cases: &[(&str, usize, &[Direction], &str, usize)] = &[
        ("    a\n    b", 2, &[Down], "    # a\n    # b", 14),
        ("    # a\n    b", 2, &[Down], "    # # a\n    # b", 16),
        ("    a\n    # b", 2, &[Down], "    # a\n    # # b", 14),
        ("    # a\n    # b", 2, &[Down], "    a\n    b", 10),
        (
            "    a\n        bcd",
            0,
            &[Down],
            "    # a\n    #     bcd",
            14,
        ),
        ("    a\nb", 0, &[Down], "#     a\n# b", 10),
        (
            "    a\n        bcd",
            5,
            &[Down],
            "    # a\n    #     bcd",
            14,
        ),
    ];
    for &(text, cursor, dirs, expected, expected_cursor) in cases {
        assert_eq!(
            toggled(".foo", text, cursor, dirs),
            (expected.to_string(), expected_cursor, false),
            "{text:?} at {cursor}"
        );
    }
}

#[test]
fn comment_and_uncomment_a_selection_round_trip_with_a_suffix() {
    for (path, commented) in [
        (".foo", "    # a\n    #     bcd"),
        (".htm", "    <!-- a -->\n    <!--     bcd -->"),
    ] {
        let mut buf = TextBuffer::new("    a\n        bcd");
        buf.set_cursor(5);
        shift_arrow(&mut buf, Down);
        let (prefix, suffix) = comment_markers(path);
        toggle_comment(&mut buf, prefix, suffix);
        assert_eq!(buf.text(), commented);
        assert_eq!(buf.selection_anchor(), None);
        shift_arrow(&mut buf, Up);
        toggle_comment(&mut buf, prefix, suffix);
        assert_eq!(buf.text(), "    a\n        bcd", "{path}");
        assert_eq!(buf.cursor(), 10);
        assert_eq!(buf.selection_anchor(), None);
    }
    // The cursor of the html case after commenting: behind `<!-- ` of the last line.
    let mut buf = TextBuffer::new("    a\n        bcd");
    buf.set_cursor(5);
    shift_arrow(&mut buf, Down);
    toggle_comment(&mut buf, "<!--", "-->");
    assert_eq!(buf.cursor(), 4 + 4 + 3 + 3 + 1 + 4 + 4 + 1);
}

#[test]
fn single_line_without_next_line_keeps_the_cursor_on_the_line() {
    // Commenting: behind the inserted prefix.
    assert_eq!(toggled(".py", "x", 1, &[]), ("# x".to_string(), 2, false));
    // Uncommenting: the column is compensated for the removed text and clamped.
    assert_eq!(
        toggled(".html", "<!-- a -->", 10, &[]),
        ("a".to_string(), 1, false)
    );
    assert_eq!(
        toggled(".py", "  # abc", 7, &[]),
        ("  abc".to_string(), 5, false)
    );
}

#[test]
fn uncommenting_removes_the_suffix_only_when_present_and_only_on_the_line() {
    // A prefix without a closing suffix: nothing else is deleted (Python removed three chars).
    assert_eq!(toggled(".html", "x\n<!-- a", 2, &[]).0, "x\na");
    assert_eq!(toggled(".html", "x\n<!--", 2, &[]).0, "x\n");
    // The suffix right behind the prefix leaves nothing behind.
    assert_eq!(toggled(".html", "<!---->", 0, &[]).0, "");
    // No space before the suffix.
    assert_eq!(toggled(".css", "/* a*/", 0, &[]).0, "a");
}

#[test]
fn ctrl_slash_style_lines_are_detected_after_the_indentation() {
    assert_eq!(toggled(".py", "\t# a", 0, &[]).0, "\ta");
    assert_eq!(toggled(".py", "\ta", 0, &[]).0, "\t# a");
}

// ---- Requirement 10.6: multi-line mode detection ---------------------------------------------

#[test]
fn multi_line_mode_uses_each_lines_own_indentation_requirement_10_6() {
    // The cursor line is indented less than the other: Python looked at `'    # b'[0:]` and
    // double-commented; every line is commented after its own indentation, so uncomment.
    let text = "# a\n    # b";
    let result = toggled(".py", text, 0, &[Down]);
    assert_eq!(result.0, "a\n    b");

    // Cursor line indented *more* than the other line.
    let text = "# a\n    # b";
    let mut buf = TextBuffer::new(text);
    buf.set_cursor(text.len());
    shift_arrow(&mut buf, Up);
    toggle_comment(&mut buf, "#", "");
    assert_eq!(buf.text(), "a\n    b");
}

#[test]
fn multi_line_mode_ignores_blank_lines_requirement_10_6() {
    // The blank line neither prevents uncommenting nor gets a comment itself.
    let result = toggled(".py", "# a\n\n# b", 0, &[Down, Down]);
    assert_eq!(result.0, "a\n\nb");
    let result = toggled(".py", "  # a\n  \n  # b", 0, &[Down, Down]);
    assert_eq!(result.0, "  a\n  \n  b");
}

#[test]
fn multi_line_comments_when_one_non_blank_line_is_not_commented() {
    let result = toggled(".py", "# a\nb", 0, &[Down]);
    assert_eq!(result.0, "# # a\n# b");
    let result = toggled(".py", "    # a\n    b\n    # c", 0, &[Down, Down]);
    assert_eq!(result.0, "    # # a\n    # b\n    # # c");
}

#[test]
fn commenting_a_selection_with_blank_lines_uses_the_smallest_indentation() {
    // Python's minimum includes the empty line, so the prefix goes to column 0, empty line
    // included; uncommenting that gives the original text back.
    let mut buf = TextBuffer::new("    a\n\n    b");
    buf.select(2, 11);
    toggle_comment(&mut buf, "#", "");
    assert_eq!(buf.text(), "#     a\n# \n#     b");
    buf.select(2, 14);
    toggle_comment(&mut buf, "#", "");
    assert_eq!(buf.text(), "    a\n\n    b");
}

#[test]
fn only_blank_lines_selected_are_commented() {
    let mut buf = TextBuffer::new("\n\n");
    buf.select(0, 1);
    toggle_comment(&mut buf, "#", "");
    assert_eq!(buf.text(), "# \n# \n");
}

#[test]
fn a_multi_line_toggle_is_one_undo_step() {
    let mut buf = TextBuffer::new("a\nb\nc");
    buf.select(0, 3);
    toggle_comment(&mut buf, "//", "");
    assert_eq!(buf.text(), "// a\n// b\nc");
    assert_eq!(buf.undo_depth(), 1);
    buf.undo();
    assert_eq!(buf.text(), "a\nb\nc");
    assert_eq!(buf.selection_range(), Some(0..3));
    buf.redo();
    assert_eq!(buf.text(), "// a\n// b\nc");
}

#[test]
fn a_single_line_toggle_with_a_suffix_is_one_undo_step() {
    let mut buf = TextBuffer::new("a\nb");
    toggle_comment(&mut buf, "<!--", "-->");
    assert_eq!(buf.text(), "<!-- a -->\nb");
    assert_eq!(buf.undo_depth(), 1);
    buf.undo();
    assert_eq!((buf.text().as_str(), buf.cursor()), ("a\nb", 0));
}

#[test]
fn an_empty_selection_toggles_the_current_line() {
    let mut buf = TextBuffer::new("a\nb");
    buf.set_cursor(1);
    buf.start_selection();
    toggle_comment(&mut buf, "#", "");
    assert_eq!(buf.text(), "# a\nb");
    assert_eq!(buf.selection_anchor(), None);
}

#[test]
fn read_only_buffers_are_not_toggled() {
    let mut buf = TextBuffer::with_read_only("a", true);
    toggle_comment(&mut buf, "#", "");
    assert_eq!(buf.text(), "a");
}
