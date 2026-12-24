//! Tests of the TextWithComment syntax (the input of `149165e:test/test_lexers.py`) through syntect's
//! parser, with the comment information the TODO overlay will use.

use std::ops::Range;

use proptest::prelude::*;
use syntect::parsing::{ParseState, ScopeStack};

use super::assets::syntaxes;
use super::theme::is_comment;
use crate::highlight::mapping::TEXT_WITH_COMMENT;

/// For every line of `text` (each line includes its `\n`, like the editor feeds the parser), the
/// merged byte ranges whose scope stack contains a comment scope.
fn comment_ranges(text: &str) -> Vec<Vec<Range<usize>>> {
    let set = syntaxes();
    let syntax = set.find_syntax_by_name(TEXT_WITH_COMMENT).unwrap();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut result = Vec::new();
    for line in text.split_inclusive('\n') {
        let ops = state.parse_line(line, set).unwrap();
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut pos = 0;
        let mut push = |from: usize, to: usize, comment: bool| {
            if !comment || from == to {
                return;
            }
            match ranges.last_mut() {
                Some(last) if last.end == from => last.end = to,
                _ => ranges.push(from..to),
            }
        };
        for (at, op) in ops {
            push(pos, at, is_comment(&stack));
            pos = at;
            stack.apply(&op).unwrap();
        }
        push(pos, line.len(), is_comment(&stack));
        result.push(ranges);
    }
    result
}

#[test]
fn comments_in_text_with_comment_match_the_python_lexer_test() {
    // The exact input of test_comments_in_text_with_comment_lexer; the last line has no newline.
    let text = "text # inline comment\n\
                # full line comment\n\
                #full line comment\n\
                text#invalid inline comment\n\
                text #inline comment\n\
                text# invalid inline comment";
    let expected: Vec<Vec<Range<usize>>> = vec![
        vec![5..21], // `text ` plain, `# inline comment` comment, newline plain
        vec![0..19], // `# full line comment`
        vec![0..18], // `#full line comment`
        vec![],      // `text#invalid inline comment`
        vec![5..20], // `text ` plain, `#inline comment`
        vec![],      // `text# invalid inline comment`
    ];
    assert_eq!(comment_ranges(text), expected);

    // The comment text and the plain text of the first line, spelled out.
    let first = text.lines().next().unwrap();
    assert_eq!(&first[5..21], "# inline comment");
    assert_eq!(&first[..5], "text ");
}

#[test]
fn indented_and_tab_separated_comments_and_edge_cases() {
    assert_eq!(comment_ranges("    # x\n"), vec![vec![4..7]]);
    assert_eq!(comment_ranges("\t# x\n"), vec![vec![1..4]]);
    assert_eq!(comment_ranges("#\n"), vec![vec![0..1]]);
    assert_eq!(comment_ranges("#"), vec![vec![0..1]]);
    assert_eq!(comment_ranges("a b #c # d\n"), vec![vec![4..10]]);
    // No string awareness: a `#` after a space inside quotes still starts a comment.
    assert_eq!(comment_ranges("x = \"a #b\"\n"), vec![vec![7..10]]);
    let none: Vec<Vec<Range<usize>>> = vec![vec![], vec![]];
    assert_eq!(comment_ranges("\n\n"), none);
    assert_eq!(
        comment_ranges("text\n# c\ntext\n"),
        vec![vec![], vec![0..3], vec![]]
    );
    assert_eq!(comment_ranges(""), Vec::<Vec<Range<usize>>>::new());
}

#[test]
fn text_with_comment_scopes() {
    let set = syntaxes();
    let syntax = set.find_syntax_by_name(TEXT_WITH_COMMENT).unwrap();
    assert_eq!(syntax.scope.build_string(), "text.plain.comments");
    let mut state = ParseState::new(syntax);
    let ops = state.parse_line("# c\n", set).unwrap();
    let mut stack = ScopeStack::new();
    let mut seen = Vec::new();
    for (_, op) in &ops {
        stack.apply(op).unwrap();
        seen.push(stack.to_string().trim().to_owned());
    }
    assert!(
        seen.iter()
            .any(|s| s == "text.plain.comments comment.line.number-sign"),
        "{seen:?}"
    );
}

proptest! {
    /// **Validates: Requirements 42.1, 42.2**
    ///
    /// Property 30: the comment span of a line starts at the first `#` that is at column 0 or
    /// follows a space or tab, and runs to the end of the line; no other text is a comment.
    #[test]
    fn text_with_comment_classifies_exactly_the_documented_spans(
        line in "[a-z #\\t]{0,24}",
        newline in any::<bool>(),
    ) {
        let text = if newline { format!("{line}\n") } else { line.clone() };
        let bytes = line.as_bytes();
        let start = (0..bytes.len()).find(|&i| {
            bytes[i] == b'#' && (i == 0 || bytes[i - 1] == b' ' || bytes[i - 1] == b'\t')
        });
        let expected: Vec<Vec<Range<usize>>> = match (start, text.is_empty()) {
            (_, true) => vec![],
            (Some(i), _) => vec![vec![i..line.len()]],
            (None, _) => vec![vec![]],
        };
        prop_assert_eq!(comment_ranges(&text), expected);
    }
}
