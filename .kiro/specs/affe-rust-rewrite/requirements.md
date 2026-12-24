# Requirements Document

## Introduction

Affe is a terminal text editor currently implemented in roughly 12,000 lines of Python on top of a heavily
patched, vendored `prompt_toolkit` 2.0.9 and `pygments` 2.21. The current implementation re-lexes the
entire visible document on every keystroke on the UI thread, runs a 1-second background loop that
re-guesses the lexer on every text change (writing temp files and spawning `diff`), and renders every
cell in Python. This specification covers a full rewrite of Affe in Rust with feature parity, replacing
`prompt_toolkit` with a new terminal UI library named `Igel` and replacing `pygments` with the syntax
highlighting stack used by `bat` (`syntect` + `two-face`). The custom `TextWithComment` lexer is ported.
Expensive behaviour that does not serve a functional purpose (lexing the whole document at startup,
content-based lexer guessing beyond cheap first-line detection) is intentionally dropped. The rewrite
replaces the Python implementation in place in the same repository; the Python implementation is removed
once feature parity is reached.

## Glossary

- **Affe**: The terminal text editor application being built, the Rust binary in `crates/affe`.
- **Igel**: The instant graphical elements library, the new terminal UI library built on top of `Crossterm`, located in `crates/igel`, providing
  the cell buffer, diff renderer, layout, widgets, focus management, and grapheme-width handling used by
  Affe.
- **Crossterm**: The third-party terminal backend crate used only for raw mode, input event parsing, and
  terminal output; all higher-level UI behaviour is implemented by Igel.
- **Editor**: The text-editing view and command layer within Affe that displays and manipulates the
  contents of a Text_Buffer.
- **Text_Buffer**: The rope-based editable text model (built on `ropey`) shared by the Editor and
  single-line input widgets, including undo/redo history, selection state, and revision tracking.
- **Highlighter**: The subsystem that assigns a syntax to an open file and produces styled spans for
  rendering, built on `syntect` and `two-face`.
- **Syntax_Mapping_Table**: The ordered set of rules that Affe uses to select a syntax definition for a
  given file name, extension, or content.
- **TextWithComment**: The custom fallback syntax, ported from the Python `TextWithCommentLexer`, that
  recognizes only line comments starting with `#` and otherwise classifies all text as plain text.
- **Git_Integration**: The subsystem that reads repository state (branch, dirty status, diff marks, blame)
  using the `git` CLI and the `similar` crate.
- **Background_Worker**: The thread that polls file system state and git repository state on a fixed
  interval and reports changes to the UI thread.
- **Completion_Engine**: The subsystem that proposes word completions for the word under the cursor based
  on an index of words in the open document.
- **Clipboard_Manager**: The subsystem that reads and writes the system clipboard, including the primary
  selection where applicable, with a file-based fallback.
- **Find_Toolbar**: The toolbar that lets a user search for literal text in the open document.
- **Replace_Toolbar**: The toolbar that lets a user search for and replace literal text in the open
  document.
- **Menu_Bar**: The menu bar (File, Edit, View, Help) that is always visible as the top row of the
  screen; F7 moves the keyboard focus between it and the text area.
- **Dialog_Manager**: The subsystem that displays modal floating dialogs (confirmation, error, read-only
  content) and restores focus when a dialog closes.
- **Line_Number_Margin**: The left-hand margin that displays line numbers.
- **Git_Diff_Margin**: The two-column left-hand margin that displays per-line git add/modify/delete marks.
- **Git_Blame_Margin**: The left-hand margin that displays per-line git blame information when blame mode
  is active.
- **Scrollbar_Margin**: The one-column right-hand margin that displays the vertical scroll position.
- **Git_Minimap_Margin**: The one-column right-hand margin, to the right of the Scrollbar_Margin, that
  displays a condensed view of git diff marks across the whole document.
- **Sunfish_Engine**: The Rust port of the `sunfish` chess engine used by the chess easter egg.
- **Paint_File**: A file with extension `.paint` or `.paint.txt` that Affe opens in the paint easter egg
  instead of the text Editor.

## Requirements

### Requirement 1: Syntax Highlighting Stack

**User Story:** As a user editing source files, I want accurate, fast syntax highlighting using the same
syntax and theme definitions as `bat`, so that highlighting matches a tool I already trust and the editor
is not slowed down by highlighting.

#### Acceptance Criteria

1. THE Highlighter SHALL use `syntect` as the highlighting engine and `two-face` as the source of `bat`'s
   curated syntax set and theme set.
2. THE Highlighter SHALL include the ported TextWithComment syntax as a hidden fallback syntax.
3. THE Highlighter SHALL take every syntax required by the Syntax_Mapping_Table from `two-face` 0.5.3
   (which already includes SSH Config, sshd_config, fstab, hosts, passwd, group, resolv, syslog, and
   Log) and SHALL vendor only the TextWithComment `.sublime-syntax` definition, accompanied by its license
   notice. Because `bat` has no systemd syntax, THE Highlighter SHALL highlight files with systemd unit
   extensions (`.service`, `.target`, and the other unit types in the Syntax_Mapping_Table) with the `INI`
   syntax.
4. THE Highlighter SHALL use Oniguruma as the regular expression engine for syntax matching.
5. WHEN Affe performs first-line content detection for an extension-less file, THE Highlighter SHALL limit
   detection to `syntect`'s built-in first-line rules (shebangs, `<?xml`, modelines).
6. THE Highlighter SHALL NOT perform content-based syntax scoring across the full file content (for
   example, treating an extension-less file containing `#include` as C or `<html>` as XML).

### Requirement 2: Igel Terminal UI Foundation

**User Story:** As a developer of Affe, I want a purpose-built terminal UI library instead of a port of
`prompt_toolkit`, so that Affe's rendering and input handling are fast and maintainable in Rust.

#### Acceptance Criteria

1. THE Igel library SHALL depend on `Crossterm` only for raw mode control, input event parsing, and
   writing output to the terminal.
2. THE Igel library SHALL implement cell buffer management, diff-based rendering, layout, widgets, focus
   management, and grapheme-width calculation without delegating this logic to `Crossterm`.
3. THE Igel library SHALL be published as a crate named `igel` within the Cargo workspace, not `tui`.

### Requirement 3: Easter Egg Feature Parity

**User Story:** As an existing Affe user, I want all current easter eggs to keep working after the
rewrite, so that I do not lose functionality I rely on or enjoy.

#### Acceptance Criteria

1. WHEN a user opens a file whose path is exactly `chess.py` as given on the command line (not
   `./chess.py`, `dir/chess.py`, or `my_chess.py`), THE Affe SHALL display the chess easter egg using the
   Sunfish_Engine for opponent moves.
2. WHEN a user opens a Paint_File, THE Affe SHALL display the paint easter egg instead of the text Editor.
3. WHEN the find text equals the replace text, matches exist, and Match Case is enabled in the
   Replace_Toolbar, THE Affe SHALL display the "Mind = Blown" animation.
4. WHEN a user opens the About dialog, THE Affe SHALL display the animated About monkey.
5. IF a legacy-format Paint_File cannot be imported, THEN THE Affe SHALL print an error message naming
   the file to standard error, SHALL NOT enter the terminal UI, and SHALL exit with a non-zero status.
6. THE Affe SHALL include the Sunfish_Engine in every release build without a build-time feature gate;
   the licence compatibility of the Sunfish_Engine with Affe's MIT licence is an accepted open risk and is
   not a release gate.

### Requirement 4: In-Place Repository Replacement

**User Story:** As a maintainer of Affe, I want the Rust implementation to replace the Python
implementation in the same repository, so that the project has one clear codebase once the rewrite is
complete.

#### Acceptance Criteria

1. THE Affe SHALL be built as a Cargo workspace located at the repository root containing at least the
   `crates/igel` and `crates/affe` crates.
2. WHEN feature parity between the Rust implementation and the Python implementation is reached, THE Affe
   repository SHALL have the Python implementation directories (`src/`, `lib/`, `test/`) removed.
3. WHEN a user runs the `install` script, THE Affe SHALL be installed by downloading a prebuilt binary for
   the detected target (Linux x86_64, Linux aarch64, macOS x86_64, macOS arm64).
4. WHEN a user runs Affe with `--update`, THE Affe SHALL download and install the prebuilt binary matching
   the current platform and architecture.
5. THE Affe release workflow SHALL build prebuilt binaries for Linux x86_64, Linux aarch64, macOS x86_64,
   and macOS arm64.

### Requirement 5: Syntax Selection and Mapping

**User Story:** As a user opening files of many kinds, so that each file is highlighted with the most
appropriate syntax, so that the ported Syntax_Mapping_Table matches Affe's documented behaviour.

#### Acceptance Criteria

1. WHEN a file name contains "requirements" (case-sensitive) and ends with `.txt`, THE Syntax_Mapping_Table
   SHALL select the Requirements.txt syntax.
2. WHEN a file name case-sensitively ends with `.conf`, `.conf.sample`, `.bb`, `.bbappend`, `.bbclass`, or
   `.inc`, and the file name is not `resolv.conf`, `cntlm.conf`, or `.tmux.conf`, THE Syntax_Mapping_Table
   SHALL select the INI syntax if any trimmed line in the file matches the pattern `[...]`, and the Bash
   syntax otherwise.
3. WHEN a file name matches an entry in the ordered suffix table defined in the design (covering, among
   others, `group`, `passwd`, `shadow`, `hosts`, `bashrc`, `.env`, `.c`/`.h`, `gitconfig`, `Cargo.lock`,
   `.npmrc`, `ssh_config`, `sshd_config`, `.gitignore`, `.gitattributes`, `COMMIT_EDITMSG`, `MERGE_MSG`,
   `git-rebase-todo`, `fstab`, `resolv.conf`, `config`/`.netrc`/`.tmux`, `README`, `Jenkinsfile`,
   `Makefile`, `build.ninja`, `CMakeLists.txt`/`.cmake`, `syslog`, `.log`, `.txt`/license/changelog files,
   `.pl`/`.perl`, `.clang-format`/`kustomization`, `.pu`/`.puml`/`.plantuml`, `.spec`, `.resource`), THE
   Syntax_Mapping_Table SHALL select the syntax associated with the first matching entry, evaluated in the
   documented order.
4. IF no entry in the Syntax_Mapping_Table matches a file by name or extension, THEN THE Highlighter SHALL
   fall back to `syntect`'s file-name and extension lookup, then to first-line content detection, then to
   plain text, in that order.
5. THE Syntax_Mapping_Table SHALL treat suffix matching as case-insensitive except where a rule is
   explicitly documented as case-sensitive.

### Requirement 6: Syntax and UI Theme

**User Story:** As a user, I want highlighted code to use a familiar, readable color theme while keeping
Affe's existing interface colors, so that the editor feels visually consistent with its current look.

#### Acceptance Criteria

1. THE Highlighter SHALL use the `bat` "Monokai Extended" theme for syntax highlighting.
2. THE Affe SHALL use the existing UI color definitions ported from `src/styles/dark.py` and
   `src/styles/common.py` for all non-syntax interface elements.

### Requirement 7: Automated Test Parity

**User Story:** As a maintainer, I want the behaviour-critical Python tests ported to Rust, so that
regressions are caught automatically without relying on a coverage threshold.

#### Acceptance Criteria

1. THE Affe test suite SHALL include ported tests covering editing commands, find/replace, syntax mapping,
   git marks, scrollbar geometry, and emoji width, equivalent in intent to the existing Python tests.
2. THE Affe test suite SHALL NOT enforce a minimum code coverage threshold.

### Requirement 8: Performance Targets

**User Story:** As a user editing large files, I want the editor to start and respond instantly, so that
editing a 100,000-line file feels as responsive as editing a small one.

#### Acceptance Criteria

1. WHEN Affe is launched, THE Affe SHALL render the first frame within 50 milliseconds.
2. WHEN a user presses a key while editing at the end of a 100,000-line file, THE Affe SHALL render the
   resulting frame within 5 milliseconds.
3. WHILE no input, timer, or background event is pending, THE Affe SHALL consume approximately 0% CPU.
4. THE Affe repository SHALL include a `criterion` benchmark suite covering keystroke-to-render latency on
   a 100,000-line file.
5. THE Affe continuous integration pipeline SHALL include a startup timing test that measures time to
   first frame.

### Requirement 9: Undo and Redo Grouping

**User Story:** As a user typing and editing text, I want undo to group my typing into sensible steps, so
that pressing undo does not erase my work one character at a time.

#### Acceptance Criteria

1. WHEN a user types consecutive printable characters without an intervening cursor jump or other command,
   THE Text_Buffer SHALL group those insertions into a single undo step.
2. WHEN a user issues a non-typing editing command, THE Text_Buffer SHALL record that command as its own
   undo step.
3. WHEN a user moves the cursor or changes the selection without editing text, THE Text_Buffer SHALL leave
   the redo stack unchanged.
4. WHEN a user performs any text edit, THE Text_Buffer SHALL clear the redo stack.

### Requirement 10: Behavioural Quirk Fixes

**User Story:** As a user of the existing Affe editor, I want known bugs fixed in the rewrite rather than
carried forward, so that the new editor behaves more correctly than the one it replaces.

#### Acceptance Criteria

1. WHEN a user toggles a line comment in a `.php` file, THE Editor SHALL insert the `//` prefix without
   appending a `*/`-style suffix.
2. WHEN a user presses the key combination for Ctrl+/, THE Editor SHALL detect it from the decoded key
   event rather than from the length of a raw escape sequence queue.
3. WHEN a user presses Ctrl+C on the last line of a document that has no trailing newline, THE Editor
   SHALL copy that line followed by a newline character to the clipboard without modifying the Text_Buffer
   contents.
4. WHEN a user performs Replace All with a replacement string containing a backslash character, THE Editor
   SHALL insert the replacement string literally rather than interpreting it as a regular expression
   escape sequence.
5. WHEN a user presses Shift+Tab with no selection while the cursor is not adjacent to any spaces on a line
   that has leading indentation, THE Editor SHALL remove up to four leading spaces from that line (`n`
   modulo 4, or 4 when `n` modulo 4 is 0, where `n` is the number of leading spaces up to the cursor) and
   keep the cursor on the same character.
6. WHEN a user toggles a comment across multiple selected lines, THE Editor SHALL determine each line's
   comment/uncomment mode from that line's own indentation, excluding blank lines from the determination,
   rather than from the cursor line's indentation alone.

### Requirement 11: Igel Rendering Architecture

**User Story:** As a developer of Affe, I want a rendering architecture that avoids unnecessary work, so
that the editor meets its performance targets on large files and slow terminals.

#### Acceptance Criteria

1. THE Igel library SHALL maintain widget state, focus, and event routing in a retained widget tree.
2. WHEN a widget is invalidated, THE Igel library SHALL draw the next frame into a back buffer before any
   output is written to the terminal.
3. WHEN a frame is rendered, THE Igel library SHALL write only the cells that changed since the previous
   frame in a single write wrapped in synchronized output.
4. WHEN multiple input or background events are pending, THE Igel library SHALL drain all pending events
   before rendering a frame.

### Requirement 12: Startup and File Validation

**User Story:** As a user launching Affe from the command line, I want clear, immediate feedback about
invalid file arguments, so that I understand why the editor did not open normally.

#### Acceptance Criteria

1. WHEN Affe is launched without a path argument, THE Affe SHALL print the version and the message "I
   need a file to open" and exit with status 0.
2. IF the path argument refers to a directory, THEN THE Affe SHALL exit with status 1.
3. IF the path argument refers to a file that is unreadable and the current user is not root, THEN THE
   Affe SHALL print a hint and exit with status 1.
4. IF the path argument refers to a file that is not writable and the current user is not root, THEN THE
   Affe SHALL prompt the user, opening the file read-only on Enter and exiting on Ctrl+C.
5. IF the parent directory of the path argument does not exist, THEN THE Affe SHALL suggest running
   `mkdir -p` and exit with status 1.
6. WHEN the path argument refers to a new file, THE Affe SHALL verify writability by creating and then
   deleting a test file before opening the Editor.
7. WHEN Affe opens a file, THE Affe SHALL set the terminal title to `affe: <basename>` and restore the
   previous terminal title on exit.

### Requirement 13: File Reading and Encoding

**User Story:** As a user opening files with different encodings and line endings, I want the file
content read correctly, so that I do not see corrupted text or unexpected line breaks.

#### Acceptance Criteria

1. WHEN Affe reads a file, THE Affe SHALL decode its content as UTF-8.
2. IF a file cannot be decoded as UTF-8, THEN THE Affe SHALL decode it as Latin-1.
3. WHEN Affe reads a file, THE Affe SHALL normalize CRLF and CR line endings to LF.
4. IF the path argument refers to a file that does not exist, THEN THE Affe SHALL open the Editor with
   empty content.

### Requirement 14: Application Layout

**User Story:** As a user, I want the editor's screen areas arranged consistently, so that I can predict
where information and controls appear.

#### Acceptance Criteria

1. THE Affe SHALL display the Menu_Bar as the top row of the screen at all times, above the top status
   bar.
2. THE Affe SHALL display a top status bar above the text area and a bottom status bar below the text
   area.
3. THE Affe SHALL display the Line_Number_Margin and Git_Blame_Margin to the left of the text area, and
   the Scrollbar_Margin and Git_Minimap_Margin to the right of the text area, with soft wrap enabled.
4. WHEN the Find_Toolbar or Replace_Toolbar is shown, THE Affe SHALL display it below the text area.
5. WHEN a Dialog is shown, THE Dialog_Manager SHALL display it as a floating layer above the rest of the
   layout.
6. WHEN the Completion_Engine offers suggestions, THE Affe SHALL display the suggestion popup anchored at
   the cursor position, limited to 16 visible rows with a scroll offset of 1.

### Requirement 15: Status Bar Content

**User Story:** As a user, I want the status bars to show the file state and cursor position, so that I
always know what I am editing and where.

#### Acceptance Criteria

1. THE Affe SHALL display the open file's path in the top status bar, followed by `*` when there are
   unsaved changes, `[READ-ONLY]` in bold when the file is read-only, and the current git branch name in
   parentheses when inside a git repository.
2. WHEN the open file is inside a git repository and `git status --porcelain` lists the file (modified,
   staged, or untracked), THE Affe SHALL display a `*` after the branch name. The `*` does not depend on
   unsaved changes in the buffer.
3. WHILE the Find_Toolbar is visible, THE Affe SHALL display one of "no search text entered", "no matches
   found", "exactly one match found", "more than one match found with a total count", or "current match
   position out of a total count" in the bottom status bar, matching the current search state.
4. WHILE the Find_Toolbar is hidden and a selection is active, THE Affe SHALL display the count of
   selected characters and the count of selected lines in the bottom status bar.
5. THE Affe SHALL display the current row and column, one-based, in the bottom status bar.
6. THE Affe SHALL display a status emoji selected at random from 🐵🙈🙉🙊🐒🦍🦧🍌 in the bottom status bar.

### Requirement 16: Character Input and Auto-Pairing

**User Story:** As a user typing code, I want brackets and quotes to pair automatically, so that I spend
less effort closing them manually.

#### Acceptance Criteria

1. WHEN a user types an opening quote character (`"` or `'`) and both the preceding and following
   characters are whitespace or a line edge, THE Editor SHALL insert the matching closing quote
   immediately after the cursor.
2. WHEN a user types an opening bracket character and the following character is whitespace, a line edge,
   the matching closing bracket with the cursor between a matching pair, or a non-matching closing
   bracket, THE Editor SHALL insert the matching closing bracket immediately after the cursor.
3. WHEN a user types a closing character that equals the character immediately following the cursor, THE
   Editor SHALL move the cursor past that character instead of inserting a duplicate.
4. WHEN a user types a printable character while a selection is active, THE Editor SHALL replace the
   selected text with the typed character.

### Requirement 17: Enter Key Behaviour

**User Story:** As a user, I want pressing Enter to do the right thing depending on context, so that
newlines, matches, and replacements behave predictably.

#### Acceptance Criteria

1. WHILE the Find_Toolbar is focused, WHEN a user presses Enter, THE Find_Toolbar SHALL move to the next
   match, excluding the current match.
2. WHILE the Replace_Toolbar is focused, WHEN a user presses Enter, THE Replace_Toolbar SHALL replace the
   current match.
3. WHILE the Completion_Engine is active, WHEN a user presses Enter, THE Completion_Engine SHALL close
   without inserting a newline.
4. WHEN a user presses Enter while a selection is active and no toolbar or completion is focused, THE
   Editor SHALL delete the selected text and insert a newline.
5. WHEN a user presses Enter with the cursor between a matching bracket or quote pair, THE Editor SHALL
   insert a newline, an indented blank line, and a second newline followed by the original indentation,
   placing the cursor on the indented blank line.
6. WHEN a user presses Enter with only whitespace characters following the cursor on the current line, THE
   Editor SHALL insert a newline followed by the current line's leading indentation.
7. WHEN a user presses Enter in any other case, THE Editor SHALL insert a newline that preserves the
   current line's indentation.

### Requirement 18: Indentation Commands

**User Story:** As a user, I want Tab and Shift+Tab to indent and unindent consistently, so that I can
format code without manually counting spaces.

#### Acceptance Criteria

1. WHEN a user presses Tab while a selection spans multiple lines, THE Editor SHALL indent every touched
   line by 4 spaces and re-establish the selection from column 0 of the first line to the end of the last
   line, preserving the original selection direction.
2. WHEN a user presses Tab with no active selection, THE Editor SHALL insert 4 space characters and SHALL
   NOT insert a tab character.
3. WHEN a user presses Shift+Tab while a selection spans multiple lines, THE Editor SHALL remove up to 4
   leading spaces from each touched non-empty line, limited to the minimum leading whitespace count among
   those lines.
4. WHEN a user presses Shift+Tab with no active selection and 1 to 4 space characters immediately precede
   the cursor, THE Editor SHALL remove `n` modulo 4 of those spaces, or 4 spaces when the result is 0.
5. WHEN a user presses Shift+Tab with no active selection, no spaces immediately preceding the cursor, and
   spaces immediately following the cursor, THE Editor SHALL remove up to 4 of those following spaces
   using the same modulo-4 rule.

### Requirement 19: Backspace and Delete Commands

**User Story:** As a user, I want Backspace and Delete to handle selections, paired characters, and
indentation sensibly, so that editing feels natural.

#### Acceptance Criteria

1. WHEN a user presses Backspace while a selection is active, THE Editor SHALL delete the selected text.
2. WHEN a user presses Backspace with the cursor directly between a matching bracket or quote pair, THE
   Editor SHALL delete both characters of the pair.
3. WHEN a user presses Backspace on a whitespace-only line with 1 or more spaces preceding the cursor, THE
   Editor SHALL remove `n` modulo 4 of those spaces, or 4 spaces when the result is 0.
4. WHEN a user presses Backspace in any other case, THE Editor SHALL delete the single character preceding
   the cursor.
5. WHEN a user presses Delete while a selection is active, THE Editor SHALL delete the selected text.
6. WHEN a user presses Delete with no active selection, THE Editor SHALL delete the single character
   following the cursor.

### Requirement 20: Cursor and Selection Navigation

**User Story:** As a user, I want arrow keys and selection shortcuts to behave consistently with common
text editors, so that navigating and selecting text feels familiar.

#### Acceptance Criteria

1. WHEN a user presses an arrow key while a selection is active and the Completion_Engine is inactive,
   THE Editor SHALL collapse the selection to its start (Left) or end (Right) without further cursor
   movement from the key press, and WHEN the key is Up or Down, THE Editor SHALL clear the selection and
   move the cursor one line up or down from the cursor position (not from the selection edge).
2. WHILE the Completion_Engine is active, WHEN a user presses Up or Down, THE Completion_Engine SHALL
   navigate to the previous or next suggestion.
3. WHEN a user presses a Shift+Arrow combination with a non-empty document, THE Editor SHALL start or
   extend a selection from the previous cursor position.
4. WHEN a user presses a Shift+Arrow combination that returns the cursor to the selection anchor, THE
   Editor SHALL clear the selection.
5. WHEN a user presses Home or End, THE Editor SHALL clear any active selection and move the cursor to the
   absolute start or end of the current line.
6. WHEN a user presses Shift+Home or Shift+End with no active selection and the cursor is not already at
   the target position, THE Editor SHALL select from the cursor to the start or end of the line.
7. WHEN a user presses Shift+Home or Shift+End with an active selection, THE Editor SHALL re-anchor the
   selection at its current maximum or minimum position and extend it to column 0 of the first selected
   line or the end of the last selected line.
8. WHEN a user presses Ctrl+Home, Ctrl+PageUp, Ctrl+End, or Ctrl+PageDown, THE Editor SHALL clear any
   active selection and move the cursor to the start or end of the document.
9. WHEN a user presses PageUp or PageDown, THE Editor SHALL clear any active selection and scroll by the
   current window height, counted from the current row.
10. WHEN a user presses Shift+PageUp or Shift+PageDown, THE Editor SHALL scroll by half of the current
    window height.

### Requirement 21: Word and Line Movement

**User Story:** As a user, I want to jump between words and reorder lines with the keyboard, so that I can
restructure code quickly.

#### Acceptance Criteria

1. WHEN a user presses Ctrl+Left or Ctrl+Right, THE Editor SHALL move the cursor to the next boundary
   between a word-character run and a non-word-character run, treating whitespace and punctuation as the
   same non-word class.
2. WHEN a user presses Ctrl+Left or Ctrl+Right while Shift is also held, THE Editor SHALL extend the
   active selection to the new cursor position instead of moving the cursor alone.
3. WHEN a user presses Ctrl+Up or Ctrl+Down, THE Editor SHALL move the current line, or all selected
   lines, up or down by one line while preserving the cursor's column and the selection's relative range.

### Requirement 22: Clipboard Keyboard Shortcuts

**User Story:** As a user, I want cut, copy, paste, and select-all to behave predictably, so that I can
move text within and between files confidently.

#### Acceptance Criteria

1. WHEN a user presses Ctrl+X while a selection is active, THE Editor SHALL cut the selected text to the
   Clipboard_Manager.
2. WHEN a user presses Ctrl+X on an empty line with no active selection, THE Editor SHALL copy a newline
   character to the Clipboard_Manager and delete that line.
3. WHEN a user presses Ctrl+X on a non-empty line with no active selection, THE Editor SHALL cut the whole
   line, including its trailing newline, to the Clipboard_Manager.
4. WHEN a user presses Ctrl+C while a selection is active, THE Editor SHALL copy the selected text to the
   Clipboard_Manager.
5. WHEN a user presses Ctrl+C on a non-empty line with no active selection, THE Editor SHALL copy the
   whole line, including its trailing newline, to the Clipboard_Manager and leave that line selected.
6. WHEN a user presses Ctrl+V, THE Editor SHALL replace the active selection, or insert at the cursor when
   no selection is active, with the Clipboard_Manager contents.
7. WHEN the Editor receives a bracketed paste, THE Editor SHALL normalize CRLF and CR sequences in the
   pasted text to LF before inserting it.
8. WHEN a user presses Ctrl+A, THE Editor SHALL select the entire document.

### Requirement 23: Undo, Redo, Save, and Mode Shortcuts

**User Story:** As a user, I want standard shortcuts for undo, redo, save, and search, so that I can rely
on muscle memory from other editors.

#### Acceptance Criteria

1. WHEN a user presses Ctrl+Z, THE Editor SHALL undo the most recent undo step.
2. WHEN a user presses Ctrl+Y, THE Editor SHALL redo the most recently undone step.
3. WHEN a user presses Ctrl+S, THE Affe SHALL save the open file.
4. WHEN a user presses Ctrl+Space, THE Completion_Engine SHALL start completion, or advance to the next
   suggestion if already active.
5. WHEN a user presses Ctrl+F, THE Affe SHALL show the Find_Toolbar and focus its input field.
6. WHEN a user presses Ctrl+R, THE Affe SHALL show the Find_Toolbar and the Replace_Toolbar and focus the
   Replace_Toolbar's input field.

### Requirement 24: Word Selection and Case Toggle

**User Story:** As a user, I want to quickly select the word under the cursor and change its case, so
that I can rename identifiers efficiently.

#### Acceptance Criteria

1. WHEN a user presses Ctrl+W and a word exists under the cursor with no active selection, THE Editor
   SHALL select that word.
2. IF a user presses Ctrl+W and no word exists under the cursor and no selection is active, THEN THE
   Editor SHALL leave the document unchanged.
3. WHEN a user presses Ctrl+T with an active selection or a word under the cursor, THE Editor SHALL toggle
   the case of that text, converting it to lowercase when it is entirely uppercase and to uppercase
   otherwise, and reselect the resulting range.

### Requirement 25: Comment Toggle Command

**User Story:** As a user, I want a single shortcut to comment or uncomment lines using the correct syntax
for the current file type, so that I can quickly annotate or silence code.

#### Acceptance Criteria

1. WHEN a user presses Ctrl+K or Ctrl+/ with no active selection, THE Editor SHALL toggle the line comment
   on the current line at its indentation, removing the prefix and, when present, the suffix if the line
   is already commented, or inserting them otherwise, and SHALL move the cursor to the start of the next
   line.
2. WHEN a user presses Ctrl+K or Ctrl+/ with a selection spanning multiple lines, THE Editor SHALL
   determine the comment prefix indentation from the minimum indentation among the selected lines and
   SHALL choose uncomment mode only when every non-blank selected line starts with the comment prefix
   after its own indentation.
3. THE Editor SHALL select the comment prefix and suffix for a file by matching the lowercased file path
   against the suffix lists in criteria 4 to 10, checked in the order given, using `#` with no suffix when
   none match.
4. WHERE the lowercased path ends in `.c`, `.h`, `.cpp`, `.hpp`, `.cc`, `.hh`, `.c++`, `.h++`, `.cp`,
   `.cxx`, `.hxx`, `.ino`, `.java`, `.groovy`, `.gradle`, `.cs`, `.go`, `.php`, `.js`, `.jsx`, `.mjs`,
   `.cjs`, `.ts`, `.tsx`, `.rs`, `.kt`, `.kts`, `.swift`, `.scala`, `.dart`, `.zig`, `.proto`, `.plantuml`,
   `.puml`, `.pu`, `.scss`, `.less`, `.sass`, or `jenkinsfile`, THE Editor SHALL use the prefix `//` with
   no suffix.
5. WHERE the lowercased path ends in `.css`, THE Editor SHALL use the prefix `/*` and the suffix `*/`.
6. WHERE the lowercased path ends in `.xml`, `.html`, `.htm`, `.xhtml`, `.launch`, `.svg`, `.xsl`,
   `.xslt`, `.xsd`, `.md`, or `.markdown`, THE Editor SHALL use the prefix `<!--` and the suffix `-->`.
7. WHERE the lowercased path ends in `.tex`, `.sty`, `.cls`, `.bib`, `.aux`, `.toc`, `.ps`, `.erl`, or
   `.hrl`, THE Editor SHALL use the prefix `%` with no suffix.
8. WHERE the lowercased path ends in `.sql`, `.lua`, `.hs`, `.elm`, `.ada`, `.adb`, or `.ads`, THE Editor
   SHALL use the prefix `--` with no suffix.
9. WHERE the lowercased path ends in `.bat` or `.cmd`, THE Editor SHALL use the prefix `REM` with no
   suffix.
10. WHERE the lowercased path ends in `.ahk`, `.lisp`, `.lsp`, `.el`, `.clj`, `.cljs`, `.scm`, or `.rkt`,
    THE Editor SHALL use the prefix `;` with no suffix.

### Requirement 26: Escape Key Priority

**User Story:** As a user, I want a single Escape key to back out of whatever I am currently doing, so
that I have one consistent way to cancel or exit.

#### Acceptance Criteria

1. WHEN a user presses Escape, THE Affe SHALL perform exactly one of the following, in priority order,
   choosing the first that applies: close the Completion_Engine if active; hide the Find_Toolbar and
   Replace_Toolbar if shown; turn off git blame mode if active; show the unsaved-changes Dialog if there
   are unsaved changes; otherwise exit Affe.

### Requirement 27: Mouse Interaction

**User Story:** As a user with a mouse, I want to click, drag, and scroll to navigate and select text, so
that I am not limited to the keyboard.

#### Acceptance Criteria

1. WHEN a user clicks within the text area or a margin, THE Editor SHALL place the cursor at the
   corresponding line and column, or at the corresponding line when the click is within a margin that has
   no column meaning.
2. WHEN a user drags with the mouse button held, THE Editor SHALL extend the selection to the current
   mouse position.
3. WHEN a user releases the mouse button without moving the pointer since the button was pressed, THE
   Editor SHALL clear the active selection.
4. WHEN a user double-clicks within 0.3 seconds within the text area, THE Editor SHALL select the word
   under the pointer, or the whole line when the double-click occurs within the Line_Number_Margin.
5. WHEN a user clicks on an unfocused widget, THE Affe SHALL move focus to that widget.
6. WHEN a user scrolls the mouse wheel and the cursor is not on the first or last visible line, THE Editor
   SHALL move the cursor to that first or last visible line at column 0, clearing the active selection.
7. WHEN a user scrolls the mouse wheel and the cursor is already on the first or last visible line, THE
   Editor SHALL scroll by a count computed from the elapsed time between wheel events, clearing the active
   selection.

### Requirement 28: Line Number and Scrollbar Margins

**User Story:** As a user, I want line numbers and a scroll position indicator, so that I can orient
myself within the document.

#### Acceptance Criteria

1. THE Line_Number_Margin SHALL be at least 3 columns wide and SHALL be exactly the number of digits in
   the total line count plus 2 when that is greater than 3.
2. THE Line_Number_Margin SHALL display each line number right-justified within the margin.
3. THE Line_Number_Margin SHALL display `↳` in bold on wrapped continuation rows instead of a line number.
4. THE Scrollbar_Margin SHALL be 1 column wide and SHALL display no arrows.
5. WHEN the document has visible content, THE Scrollbar_Margin SHALL display a thumb whose top and bottom
   positions are computed from the proportion of the document currently visible.
6. IF the document has no content, THEN THE Scrollbar_Margin SHALL render nothing.
7. WHEN a user presses the left mouse button on the Scrollbar_Margin thumb and drags it, THE Editor SHALL
   scroll so that the thumb follows the pointer, showing the end of the document when the thumb reaches
   the bottom of the margin.
8. WHEN a user presses the left mouse button on the Scrollbar_Margin outside the thumb, THE Editor SHALL
   scroll so that the middle of the thumb is under the pointer and SHALL continue the drag from there.
9. WHEN dragging the Scrollbar_Margin scrolls the cursor out of the text area, THE Editor SHALL move the
   cursor to the nearest row inside the text area and clear the active selection; otherwise THE Editor
   SHALL keep the cursor position and the selection.
10. WHERE the text view of a help dialog or the completion popup displays a scrollbar, THE Affe SHALL
    scroll it by dragging its thumb or pressing its track as in criteria 7 and 8, without changing the
    completion popup's selection.

### Requirement 29: Git Diff and Minimap Margins

**User Story:** As a user editing a tracked file, I want to see which lines changed relative to git at a
glance, so that I can review my edits before committing.

#### Acceptance Criteria

1. WHILE the open file is tracked by git and has uncommitted line changes, THE Git_Diff_Margin SHALL
   display an added, modified, or deleted mark on each affected line, computed from a line-level diff
   against the file's indexed content.
2. WHEN a line has no git mark, THE Git_Diff_Margin SHALL display two blank columns for that line.
3. THE Git_Minimap_Margin SHALL be 1 column wide and positioned to the right of the Scrollbar_Margin.
4. WHEN the full document fits within the visible height, THE Git_Minimap_Margin SHALL light the row
   corresponding to each line that has a Git_Diff_Margin mark.
5. WHEN the full document does not fit within the visible height, THE Git_Minimap_Margin SHALL light the
   row computed by scaling each marked line's position to the visible height.

### Requirement 30: Git Blame Margin

**User Story:** As a user investigating code history, I want to toggle inline git blame information, so
that I can see who last changed each line without leaving the editor.

#### Acceptance Criteria

1. WHEN a user toggles git blame mode on with Ctrl+B, THE Git_Blame_Margin SHALL display, for each line,
   the commit hash, author date, and author name and summary from `git blame --line-porcelain`.
2. WHEN a line's blame hash is all zeros, THE Git_Blame_Margin SHALL display "not committed yet" in
   reverse video for that line instead of commit details.
3. WHILE git blame mode is active and the open file has unsaved changes, THE Git_Blame_Margin SHALL
   display a reversed-video message prompting the user to save to refresh the blame information.
4. WHEN git blame mode is active, THE Git_Blame_Margin SHALL be 0 columns wide when git blame mode is
   inactive.

### Requirement 31: Text Overlays

**User Story:** As a user, I want visual cues for the word under my cursor, whitespace, matching brackets,
and TODO comments, so that I can read and navigate code more easily.

#### Acceptance Criteria

1. WHILE the cursor is on a word, THE Editor SHALL highlight every occurrence of that exact word elsewhere
   in the visible text.
2. WHILE the Find_Toolbar has an active query, THE Editor SHALL highlight every visible match, using a
   distinct style for the current match.
3. THE Editor SHALL render leading, trailing, and multiple consecutive interior space characters as a
   visible middle-dot glyph, substituting a period when the middle-dot glyph cannot be encoded.
4. THE Editor SHALL render tab characters as a visible glyph run spanning the tab stop width of 4 columns.
5. WHEN the character under or immediately before the cursor is a bracket character, THE Editor SHALL
   highlight that bracket and its matching counterpart when the counterpart is within 5,000 characters.
6. WHEN a comment span contains the case-insensitive text "TODO", THE Editor SHALL highlight that
   occurrence with a distinct style.

### Requirement 32: Find Toolbar

**User Story:** As a user, I want to search the open document for literal text, so that I can locate
content quickly.

#### Acceptance Criteria

1. WHEN a user types in or edits the Find_Toolbar's query field, THE Find_Toolbar SHALL search for the
   query as a case-insensitive literal substring unless Match Case is enabled.
2. IF the current query has no matches, THEN THE Find_Toolbar SHALL display its query field in the
   no-match style.
3. WHEN a user activates "Up" or "Down" in the Find_Toolbar, THE Find_Toolbar SHALL move the current match
   to the previous or next occurrence, wrapping around the document.
4. WHEN the open document's text changes while the Find_Toolbar is shown, THE Find_Toolbar SHALL
   re-evaluate matches without moving the current match.
5. WHEN a user closes the Find_Toolbar, THE Affe SHALL search from the cursor position, including the
   character at the cursor, and select the match when one is found before returning focus to the Editor.

### Requirement 33: Replace Toolbar

**User Story:** As a user, I want to replace text I find, either one occurrence at a time or throughout
the document, so that I can make bulk edits safely.

#### Acceptance Criteria

1. WHEN a user activates "Replace" in the Replace_Toolbar, THE Replace_Toolbar SHALL replace the currently
   selected match and move to the next match.
2. WHEN a user activates "Replace All" in the Replace_Toolbar, THE Replace_Toolbar SHALL replace every
   literal occurrence of the query in the document with the replacement text.
3. WHEN the Find_Toolbar and Replace_Toolbar are both shown, THE Affe SHALL move keyboard focus between
   their fields and buttons in a fixed order on Tab, and in the reverse order on Shift+Tab.

### Requirement 34: Main Menu and Help Content

**User Story:** As a user who prefers menus over shortcuts, I want a discoverable menu with access to
help content, so that I can find every feature without memorizing keys.

#### Acceptance Criteria

1. WHEN a user presses F7, THE Affe SHALL move the keyboard focus from the text area to the Menu_Bar,
   and from the Menu_Bar back to the text area, leaving the Menu_Bar visible in both states.
2. THE Menu_Bar SHALL expose File, Edit, View, and Help menus containing the actions and keyboard shortcut
   labels documented for Affe.
3. WHILE git blame mode is active, THE Menu_Bar SHALL display the View menu's git blame item with a
   selected-state marker.
4. WHEN a user activates "Readme" from the Help menu or presses F12, THE Affe SHALL display the Readme
   content in a scrollable read-only Dialog.
5. WHILE the Menu_Bar has the keyboard focus, THE Menu_Bar SHALL highlight the selected menu title and
   display that menu's drop-down.

### Requirement 35: Modal Dialogs

**User Story:** As a user, I want confirmation and error dialogs for risky or failed actions, so that I do
not lose work or stay confused about why something did not happen.

#### Acceptance Criteria

1. WHEN a user attempts to exit Affe with unsaved changes, THE Dialog_Manager SHALL display a dialog
   offering "Go back", "Save & Exit", and "Exit without saving".
2. WHEN the Background_Worker detects that the file on disk has changed and the in-memory buffer differs
   from the version last read from disk, THE Dialog_Manager SHALL display a dialog offering "Ignore" and
   "Reload from disk".
3. WHEN a user confirms "Perform git checkout" in the restore-from-git dialog and the operation fails, THE
   Dialog_Manager SHALL display an error dialog reporting the failure.
4. WHEN a user presses Escape while any Dialog is shown, THE Dialog_Manager SHALL close that Dialog and
   restore focus to the previously focused widget.

### Requirement 36: Autocompletion

**User Story:** As a user typing identifiers, I want word completion suggestions drawn from the current
document, so that I can type long names faster.

#### Acceptance Criteria

1. WHEN a user presses Ctrl+Space, THE Completion_Engine SHALL propose completions for the word-character
   run immediately preceding the cursor, built from words found elsewhere in the document.
2. THE Completion_Engine SHALL rank candidate words by case-sensitive prefix match first, case-insensitive
   prefix match second, and case-insensitive subsequence match third, sorting each group
   case-insensitively.
3. WHEN a user accepts a completion, THE Completion_Engine SHALL replace the prefix with the selected
   word.
4. WHILE the Completion_Engine is active, WHEN a user types an additional word character, THE Completion_Engine
   SHALL update its suggestions for the new prefix.
5. WHILE the Completion_Engine is active, WHEN a user types a non-word character or presses Escape, THE
   Completion_Engine SHALL close without inserting a suggestion.

### Requirement 37: Clipboard Backend Integration

**User Story:** As a user on Linux, Wayland, X11, or macOS, I want clipboard operations to use the correct
system mechanism automatically, so that copy and paste interoperate with other applications.

#### Acceptance Criteria

1. WHILE the session type is Wayland, THE Clipboard_Manager SHALL read and write the clipboard using
   `wl-paste` and `wl-copy`.
2. WHILE the session type is X11, THE Clipboard_Manager SHALL read and write the clipboard using `xclip`.
3. WHILE running on macOS, THE Clipboard_Manager SHALL read and write the clipboard using `pbpaste` and
   `pbcopy`.
4. IF no supported system clipboard mechanism is available or a clipboard command fails, THEN THE
   Clipboard_Manager SHALL fall back to a base64-encoded file at `$TMPDIR/affe_clipboard_<user>` created
   with file mode 0600.
5. WHEN Affe starts on Linux without `--headless` and without `AFFE_HEADLESS` set, and the required
   clipboard tool for the detected session type is missing, THE Affe SHALL print a hint and exit with
   status 1.

### Requirement 38: Background External File Change Detection

**User Story:** As a user who may edit a file outside Affe while it is open, I want Affe to notice and
let me reconcile the change, so that I do not silently lose or overwrite edits.

#### Acceptance Criteria

1. WHILE Affe is not currently saving and the Editor is focused, THE Background_Worker SHALL check the
   open file's modification time, change time, size, and inode at a fixed interval.
2. WHEN the Background_Worker detects a change in the file's status information, or 10 seconds have
   elapsed since the last re-read, THE Background_Worker SHALL re-read the file from disk.
3. IF the re-read file content cannot be decoded, THEN THE Background_Worker SHALL skip that check cycle
   without reporting an error to the user.
4. WHEN the re-read file content differs from the last-saved content and the in-memory buffer also
   differs from the last-saved content, THE Background_Worker SHALL report the conflict for the
   Dialog_Manager to display.

### Requirement 39: Background Git Status Detection

**User Story:** As a user working in a git repository, I want branch, dirty, and diff information to stay
current automatically, so that the margins and status bar reflect reality without manual refresh.

#### Acceptance Criteria

1. WHEN Affe opens a file, THE Git_Integration SHALL locate the repository root by walking up from the
   file's real path looking for a `.git` entry, resolving `gitdir:` worktree and submodule references.
2. WHEN the Background_Worker detects a change in the git fingerprint, or 10 seconds have elapsed since
   the last refresh, THE Git_Integration SHALL re-query the branch name, dirty status, untracked status,
   and indexed file content.
3. WHEN the current branch is detached (`git rev-parse --abbrev-ref HEAD` prints `HEAD`), THE
   Git_Integration SHALL report the branch name as `detached*`.
4. WHEN the in-memory buffer's text changes, THE Git_Integration SHALL recompute the Git_Diff_Margin marks
   from a line-level diff between the indexed content and the current buffer content.

### Requirement 40: Git Blame Data Retrieval

**User Story:** As a user with git blame mode active, I want blame data to refresh when the underlying
commit history or file changes, so that the information I see stays accurate.

#### Acceptance Criteria

1. WHILE git blame mode is active, WHEN the git fingerprint changes, THE Git_Integration SHALL re-run
   `git blame --line-porcelain` for the open file and update the Git_Blame_Margin.
2. IF a blame refresh fails because the file is not tracked by git, THEN THE Dialog_Manager SHALL display
   an error dialog reporting that the file is not tracked.
3. IF a blame refresh fails for any other reason, THEN THE Git_Integration SHALL retry on the next
   Background_Worker tick.

### Requirement 41: File Saving Semantics

**User Story:** As a user saving a file, I want whitespace cleanup and newline handling that respects
git-tracked content, so that my commits do not pick up unrelated whitespace churn.

#### Acceptance Criteria

1. IF the open file is read-only, THEN THE Affe SHALL NOT write any content to disk when save is
   triggered.
2. WHEN a tracked file is saved, THE Affe SHALL strip trailing whitespace from every line except lines
   that are unchanged relative to the git index.
3. WHEN an untracked file is saved, THE Affe SHALL strip trailing whitespace from every line.
4. WHEN a file is saved, THE Affe SHALL ensure the file ends with a single trailing newline unless the
   last line is unchanged relative to the git index.
5. WHEN a file is saved, THE Affe SHALL write the content as UTF-8 with LF line endings in place,
   preserving the file's inode and permissions, and restore the cursor to its row and column after the
   write.

### Requirement 42: Highlighting Behaviour and Printing

**User Story:** As a user, I want highlighting to update when it matters and to be usable from the command
line, so that syntax stays correct as I edit and so I can render a highlighted file without opening the
interactive editor.

#### Acceptance Criteria

1. THE TextWithComment syntax SHALL classify a line matching `^#.*$` as a comment, and the portion of a
   line matching `(?<=[ \t])#.*$` as a comment, leaving all other text unclassified.
2. THE TextWithComment syntax SHALL NOT classify `text#foo` or `text# foo` as containing a comment.
3. WHEN Affe loads a file, saves a file, changes the open file's path, or the first line of the file
   changes, THE Highlighter SHALL re-run syntax detection for that file.
4. WHEN Affe computes whether a TODO occurs inside a comment for the TODO overlay, THE Highlighter SHALL
   use the comment scope information produced for the current syntax.
5. WHEN a user runs Affe with `--print <path>`, THE Affe SHALL print the full highlighted content of the
   file at `<path>` to standard output.
6. IF a user runs Affe with `--print <path>` and `<path>` does not exist, THEN THE Affe SHALL exit with
   status 1.
