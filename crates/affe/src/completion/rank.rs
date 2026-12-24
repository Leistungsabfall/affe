//! The word filters and the fuzzy match of `get_autocomplete_suggestions`
//! (`149165e:src/util/text_helper.py`): which words may be proposed at all, and when a word contains the
//! typed prefix as a (case-insensitive) subsequence.
//!
//! # `\w` and `isalpha`
//!
//! A word is a run of [`is_word_char`] chars, the same class the editor uses for word jumps and
//! the word under the cursor: Unicode alphanumerics and `_` (Python's `\w`). "Alphabetic", where
//! the Python code says `str.isalpha()`, is [`is_alpha`]: alphabetic and not numeric. That is
//! exactly Python's set of letters (categories `L*`) except for the combining marks that Unicode
//! also counts as alphabetic (`Other_Alphabetic`); a word cannot start with one in practice.

use crate::editor::navigation::is_word_char;

/// `str.isalpha()` for one char: a letter, not a number such as `Ⅷ` (which Rust also calls
/// alphabetic).
pub fn is_alpha(c: char) -> bool {
    c.is_alphabetic() && !c.is_numeric()
}

/// Whether `word` (a run of word chars) may be proposed: the filter of
/// `filter_possible_matches` without the comparisons with the word under the cursor and the
/// prefix, which depend on the query. It needs more than one char, and the first char must be a
/// letter, or an underscore if the word contains a letter somewhere.
///
/// So `__`, `__2`, `1234` and `a` are never proposed, `a2`, `_x` and `__main` are.
pub fn is_candidate(word: &str) -> bool {
    let mut chars = word.chars();
    let (Some(first), Some(_)) = (chars.next(), chars.next()) else {
        return false;
    };
    is_alpha(first) || (first == '_' && word.chars().any(is_alpha))
}

/// Calls `f` with every candidate word of `text` (every maximal run of word chars that passes
/// [`is_candidate`]); `text` may contain line breaks.
pub fn for_each_candidate(text: &str, mut f: impl FnMut(&str)) {
    let mut start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        match (is_word_char(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if is_candidate(&text[s..i]) {
                    f(&text[s..i]);
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start
        && is_candidate(&text[s..])
    {
        f(&text[s..]);
    }
}

/// The fuzzy test of group 3 for one prefix, prepared once and applied to many words.
pub struct Fuzzy {
    prefix_len: usize,
    lowered: Vec<char>,
    /// The lower-cased prefix as bytes, if it is ASCII.
    ascii: Option<Vec<u8>>,
}

impl Fuzzy {
    /// A matcher for `prefix`.
    pub fn new(prefix: &str) -> Fuzzy {
        Fuzzy {
            prefix_len: prefix.chars().count(),
            lowered: prefix.to_lowercase().chars().collect(),
            ascii: prefix
                .is_ascii()
                .then(|| prefix.to_ascii_lowercase().into_bytes()),
        }
    }

    /// Whether `word` (whose lower-case form is `lower`) contains the prefix chars in order,
    /// ignoring case: Python's `fuzzy_match`.
    pub fn matches(&self, word: &str, lower: &str) -> bool {
        if let Some(prefix) = &self.ascii
            && word.is_ascii()
        {
            // Lower-casing keeps ASCII words the same length, so this is the plain subsequence
            // test the Python loop amounts to.
            let mut rest = lower.as_bytes();
            for &p in prefix {
                match rest.iter().position(|&b| b == p) {
                    Some(i) => rest = &rest[i + 1..],
                    None => return false,
                }
            }
            return true;
        }
        fuzzy_match_literal(self.prefix_len, &self.lowered, word)
    }
}

/// Python's `fuzzy_match(word)` for `prefix` (see [`fuzzy_match_literal`]), the reference the
/// optimized [`Fuzzy`] is tested against.
pub fn fuzzy_match_python(prefix: &str, word: &str) -> bool {
    let lowered: Vec<char> = prefix.to_lowercase().chars().collect();
    fuzzy_match_literal(prefix.chars().count(), &lowered, word)
}

/// A literal port of Python's `fuzzy_match`, used for words and prefixes with non-ASCII chars:
///
/// ```python
/// if len(prefix) > len(word): return False
/// matches = 0
/// needed_matches = len(prefix)
/// for char_prefix in prefix.lower():
///     for index, char_word in enumerate(word.lower()):
///         if char_word == char_prefix:
///             word = word[index + 1:]
///             matches += 1
///             break
/// return matches == needed_matches
/// ```
///
/// Each prefix char is searched in the lower-cased rest of the word, and the rest is then cut on
/// the *original-case* word at the index found in the lower-cased one. For almost every text the
/// two have the same length and this is the subsequence test. They differ when lower-casing
/// changes the number of chars (`İ` becomes two chars): the cut then lands elsewhere, and
/// `matches == needed_matches` compares against the length of the prefix *before* lower-casing.
/// Both are kept, so the results are Python's.
fn fuzzy_match_literal(prefix_len: usize, lowered_prefix: &[char], word: &str) -> bool {
    let mut rest: Vec<char> = word.chars().collect();
    if prefix_len > rest.len() {
        return false;
    }
    let mut matches = 0;
    for &wanted in lowered_prefix {
        let lowered: Vec<char> = rest
            .iter()
            .collect::<String>()
            .to_lowercase()
            .chars()
            .collect();
        if let Some(index) = lowered.iter().position(|&c| c == wanted) {
            rest = rest.get(index + 1..).unwrap_or_default().to_vec();
            matches += 1;
        }
    }
    matches == prefix_len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_follow_the_python_filter() {
        for word in ["ab", "a2", "_x", "__main", "Bar", "über", "日本", "_é"] {
            assert!(is_candidate(word), "{word}");
        }
        for word in ["", "a", "_", "__", "__2", "1234", "2a", "_1", "Ⅷ", "ⅧⅧ"] {
            assert!(!is_candidate(word), "{word}");
        }
    }

    #[test]
    fn candidates_are_found_in_text_with_any_separators() {
        let mut found = Vec::new();
        for_each_candidate("  foo,bar_baz\n_x 7 a $$ ab", |w| found.push(w.to_owned()));
        assert_eq!(found, ["foo", "bar_baz", "_x", "ab"]);
        let mut found = Vec::new();
        for_each_candidate("end", |w| found.push(w.to_owned()));
        assert_eq!(found, ["end"]);
    }

    fn fuzzy(prefix: &str, word: &str) -> bool {
        Fuzzy::new(prefix).matches(word, &word.to_lowercase())
    }

    #[test]
    fn fuzzy_is_a_case_insensitive_subsequence_test() {
        assert!(fuzzy("subss", "subsystem"));
        assert!(fuzzy("AN", "APP_NAME"));
        assert!(fuzzy("an", "APP_NAME"));
        assert!(fuzzy("rapi", "artificial_port_identifier"));
        assert!(!fuzzy("subsss", "subsystem"));
        assert!(!fuzzy("baild", "clipboard"));
        assert!(!fuzzy("abc", "ab"));
        assert!(fuzzy("", "anything"));
    }

    #[test]
    fn non_ascii_goes_through_the_literal_port() {
        // Expected values are the results of the Python function itself.
        assert!(fuzzy("ÜM", "übermensch"));
        assert!(!fuzzy("ue", "Übermensch"));
        assert!(!fuzzy("xü", "übermensch"));
        // `İ` lower-cases to two chars, `i` and a combining dot. The prefix `İ` then matches
        // twice but needs one match, the cut after a match lands inside the word...
        assert!(!fuzzy("İ", "İİ"));
        assert!(
            !fuzzy("ab", "İab"),
            "the cut after `a` is past the end of `İab`"
        );
        assert!(fuzzy("b", "İİab"));
        assert!(fuzzy("i", "xİ"));
        assert!(fuzzy("İb", "İİb"));
        // ...and the lower case of a final sigma depends on its position in the word.
        assert!(!fuzzy("σ", "ΑΣ"));
    }

    #[test]
    fn the_ascii_fast_path_agrees_with_the_literal_port() {
        for (prefix, word) in [
            ("ab", "AxBx"),
            ("ba", "AxBx"),
            ("abc", "cba"),
            ("aa", "a"),
            ("aa", "aXa"),
            ("_", "a_b"),
        ] {
            let fuzzy_fast = fuzzy(prefix, word);
            assert_eq!(
                fuzzy_fast,
                fuzzy_match_python(prefix, word),
                "{prefix} in {word}"
            );
        }
    }
}
