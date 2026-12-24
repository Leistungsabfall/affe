//! Word under the cursor: `HighlightWordUnderCursorProcessor` and `text_helper.get_word_under_cursor`.

use super::{Classes, LineCells};
use crate::editor::navigation::is_word_char;

/// `get_word_under_cursor`: the run of word chars (`\w`) that ends at the cursor, if the cursor is
/// on a word char *or* something is selected, followed by the run that starts at the cursor.
/// `before` and `after` are the text of the cursor's line before and after the cursor.
///
/// So with a plain cursor the word is only found when the cursor is on one of its chars (not just
/// after its last one); with a selection the word touching the cursor from the left counts too.
pub fn under_cursor(before: &str, after: &str, has_selection: bool) -> String {
    let on_word = after.chars().next().is_some_and(is_word_char);
    let mut word = String::new();
    if on_word || has_selection {
        let start = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| is_word_char(c))
            .last()
            .map_or(before.len(), |(i, _)| i);
        word.push_str(&before[start..]);
    }
    word.extend(after.chars().take_while(|&c| is_word_char(c)));
    word
}

/// Marks every `\w+` token of the line that equals `word` (nothing for an empty `word`).
pub fn apply(line: &mut LineCells<'_>, word: &str) {
    if word.is_empty() {
        return;
    }
    let text = line.text;
    let mut run_start: Option<(usize, usize)> = None; // (char index, byte index)
    let mut matches = Vec::new();
    let mut chars = 0;
    for (byte, c) in text.char_indices() {
        match (is_word_char(c), run_start) {
            (true, None) => run_start = Some((chars, byte)),
            (false, Some((start, start_byte))) => {
                if &text[start_byte..byte] == word {
                    matches.push(start..chars);
                }
                run_start = None;
            }
            _ => {}
        }
        chars += 1;
    }
    if let Some((start, start_byte)) = run_start
        && &text[start_byte..] == word
    {
        matches.push(start..chars);
    }
    for range in matches {
        for cell in line.cells_in(range) {
            cell.classes.insert(Classes::WORD);
        }
    }
}
