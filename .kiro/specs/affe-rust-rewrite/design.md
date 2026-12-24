# Design Document

## Overview

This design rewrites Affe, a terminal text editor, from Python to Rust. It replaces `prompt_toolkit` with
a new terminal UI library, `Igel`, built directly on `Crossterm`'s raw-mode/input/output primitives, and
replaces `pygments` with `syntect` driven by `two-face`'s `bat`-compatible syntax and theme sets. The
rewrite is a drop-in behavioural replacement: every key binding, margin, dialog, toolbar, background task,
and easter egg documented in the requirements is ported, while two specific classes of expensive, low-value
work are intentionally dropped — eagerly lexing the whole document at startup, and content-based lexer
guessing beyond `syntect`'s cheap first-line detection.

The rewrite replaces the Python implementation in place inside the same repository. The two implementations
do not need to run side by side in production; the Rust implementation is developed to parity and then the
Python directories are deleted (Requirement 4).

## Architecture

### Workspace layout

```
Cargo.toml                 (workspace; exact version pins; Cargo.lock committed)
rust-toolchain.toml        (pinned stable)
crates/igel/              TUI library
  src/terminal.rs  event.rs  key.rs  style.rs  text.rs  buffer.rs (cell grid)
      render.rs (diff)  layout.rs  widget.rs (tree, focus, hit-testing)
      textbuf.rs (rope editing core)  widgets/*  testing.rs (TestBackend)
crates/affe/
  build.rs                 two-face SyntaxSet + TextWithComment -> embedded syntect dump
  syntaxes/                TextWithComment (the only vendored syntax; with licence notes)
  src/ cli  file  editor/(view, commands, overlays)  highlight/(map, worker, theme)
       git/  clipboard/  background/  ui/(statusbars, find, menus, dialogs)
       eggs/(chess, sunfish, paint, anim)
```

`crates/igel` has no dependency on anything Affe-specific; it is a general retained-mode terminal UI
library. `crates/affe` is the editor application and is the only crate that depends on `syntect`,
`two-face`, git, and clipboard integrations.

### Igel rendering architecture rationale

A full 200×60 terminal redraw costs microseconds in Rust — raw drawing throughput is not the bottleneck.
What determines whether Affe hits its performance targets (Requirement 8, Requirement 11) is:

1. No idle work: the UI thread blocks on a channel when nothing is pending.
2. Minimal terminal output: only changed cells are written, in one `write` call.
3. Touching only visible lines: highlighting, overlays, and margins operate on the viewport, not the
   whole document.
4. Coalescing bursts: paste and mouse-wheel events are drained and merged before a single render.

Given these constraints, the architecture is:

- **Retained widgets**: widget state, focus, and event routing live in Igel, analogous to
  `prompt_toolkit` containers, so that only the parts of the tree that changed need to be considered
  during a render pass.
- **Immediate drawing on invalidation**: a frame is drawn into a back buffer only when something marks
  the UI invalidated; otherwise the UI thread is idle.
- **Cell-diff rendering**: the renderer diffs the new back buffer against the previous frame and writes
  only the changed cells, with minimal cursor-position and SGR escape sequences, wrapped in a single
  `write` guarded by synchronized output (DEC private mode 2026) to avoid partial-frame tearing.
- **Event draining**: the event loop drains all pending events from the channel before rendering once,
  so that a burst of input (fast typing, a pasted block, a fast mouse wheel) produces one render instead
  of many.
- **Cursor re-sync**: after drawing a line containing wide graphemes, the renderer re-synchronizes the
  terminal's reported cursor column, to work around terminals that draw some emoji narrower than their
  nominal width.

### Threads and data flow

```mermaid
flowchart LR
  IN[Input thread\ncrossterm read] -->|Key/Mouse/Paste/Resize| CH((UI channel))
  HL[Highlighter worker] -->|spans for viewport| CH
  BG[Background worker\n1 s tick: stat file + git fingerprint] -->|ExternalChange / GitMarks / Blame / Branch| CH
  CH --> UI[UI thread\ndrain + coalesce -> apply -> render if invalidated]
  UI -->|rope snapshot, edit range, viewport| HL
  UI -->|rope snapshot on revision change| BG
  UI --> R[igel renderer\ncell diff -> single write]
```

`ropey` ropes are cloned in O(1) with structural sharing, so the Highlighter worker and the Background
worker receive cheap immutable snapshots of the `Text_Buffer` content instead of taking a lock on the live
buffer. The UI thread never blocks on highlighting, git subprocess calls, or file system access; all three
report results asynchronously over the UI channel and the UI thread applies them opportunistically.

### Incremental highlighting

- The embedded syntax-set dump (produced by `build.rs`) is deserialized on the Highlighter worker thread in
  parallel with rendering the first, unhighlighted frame, so first-frame latency (Requirement 8.1) is not
  blocked on `syntect` initialization; highlighting appears a few frames later.
- Checkpoints of `(ParseState, HighlightState)` are taken roughly every 32 lines. Highlighted line spans
  near the viewport are kept in an LRU cache. Styles are interned as `u16` indices into a style table to
  keep span storage compact. Every span carries an `is_comment` flag (true when `comment` is present in the
  scope stack) so the TODO overlay (Requirement 31.6) does not need its own comment detector.
- On edit: checkpoints after the edit are shifted by the line delta; re-parsing starts from the last
  checkpoint before the edit and stops as soon as the newly computed parser state equals the next existing
  checkpoint's state (both `ParseState` and `HighlightState` implement `Clone` and `PartialEq`). The
  comparison is conservative: states that sit inside a regex-capture construct never compare equal,
  because the `onig` `Region` held in the state compares by pointer. Early stop therefore does not fire
  there and the parse runs on to the end of the pending range. The result is never wrong, only slower.
- Work is prioritized: visible lines are parsed first; coverage is then extended toward end-of-file in
  small, preemptible chunks so a keystroke is never blocked behind a large pending parse.
- Jumping into an unparsed region (for example Ctrl+End on a freshly opened 100,000-line file) is handled by
  approximating highlighting from a fresh parser state started 200 lines above the viewport; this
  approximate result is replaced by the exact result once the full incremental pass catches up.
- Lines longer than 16 KiB are rendered unhighlighted to bound worst-case parse time per line.
- Syntax re-detection (Requirement 42.3) runs on load, on save, on path change, and whenever the first line
  of the file changes. The Yocto INI-vs-Bash content check (Requirement 5.2) scans the whole text but only
  runs on load and save, never per keystroke.

### Syntax mapping table

Evaluated top to bottom; the first matching rule wins (Requirement 5):

1. `requirements*.txt` (case-sensitive: file name contains `requirements` and ends with `.txt`) →
   Requirements.txt
2. Yocto endings (case-sensitive) `.conf`, `.conf.sample`, `.bb`, `.bbappend`, `.bbclass`, `.inc`,
   excluding `resolv.conf`, `cntlm.conf`, `.tmux.conf` → INI if any trimmed line is `[...]`, else Bash
3. Ordered suffix table (first match wins):

   | Suffixes | Syntax |
   |---|---|
   | `group`, `passwd` | group / passwd (from two-face) |
   | `shadow` | TextWithComment |
   | `hosts` | hosts (from two-face) |
   | `bashrc`, `profile`, `interfaces`, `.uuu`, `.ac`, `.m4` | Bash |
   | `.env` | DotENV |
   | `.c`, `.h`, `.c.in`, `.h.in` | C |
   | `gitconfig` | Git Config |
   | `Cargo.lock` | TOML |
   | `.npmrc` | INI |
   | `ssh_config`, `/.ssh/config` (and `.ssh/config`) | SSH Config (from two-face) |
   | `sshd_config` | sshd_config (from two-face) |
   | `gitignore` | Git Ignore |
   | `gitattributes` | Git Attributes |
   | `commit_editmsg`, `merge_msg` | Git Commit |
   | `git-rebase-todo` | Git Rebase Todo |
   | `fstab` | fstab (from two-face) |
   | `resolv.conf` | resolv (from two-face) |
   | `config`, `.netrc`, `_netrc`, `.tmux`, `.conf` | TextWithComment |
   | `readme`, `readme.md` | Markdown |
   | `jenkinsfile` | Groovy |
   | `Makefile`, `Makefile.in`, `Makefile.am` | Makefile |
   | `build.ninja` | Ninja |
   | `cmakelists.txt`, `.cmake` | CMake |
   | `syslog` | syslog (from two-face) |
   | `.log` | Log (from two-face) |
   | `.txt`, `.text`, `license`, `changelog`, `changes`, `authors` | Plain Text |
   | `.pl`, `.perl` | Perl |
   | `clang-format`, `kustomization.yaml`, `kustomization.yml`, `kustomization` | YAML |
   | `.pu`, `.puml`, `.plantuml` | Objective-C (kept hack; no PlantUML syntax available) |
   | `.spec` | Python |
   | `.resource` | Robot Framework |

4. `syntect` lookup by file name / extension. `bat` has no systemd syntax, so the systemd unit extensions
   (`.service`, `.target`, …) are mapped to `INI` by the mapping code.
5. `syntect` first-line detection (shebang, `<?xml`, modelines)
6. Plain Text

TextWithComment is a hidden `.sublime-syntax` with scope `text.plain.comments`:
`^#.*$` → `comment.line.number-sign`; `(?<=[ \t])#.*$` → `comment.line.number-sign`; everything else is
unscoped text (Requirement 1.2, Requirement 42.1, Requirement 42.2).

### Other design points

- **Completion** (Requirement 36): a word index (`BTreeMap<(lower-cased word, word), count>`, so that
  iteration is already in the order the ranking needs) is updated incrementally per edited line
  from the `Text_Buffer`'s edit log; it never rescans the whole buffer per keystroke. Ranking groups
  candidates into case-sensitive-prefix, case-insensitive-prefix, and case-insensitive-subsequence tiers,
  each sorted case-insensitively.
- **Find** (Requirement 32): match count is cached per `(revision, query, match_case)` and computed with
  `memchr::memmem`, using a lower-cased copy of the buffer text cached for case-insensitive search.
- **Git** (Requirement 29, Requirement 39): the branch comes from `git rev-parse --abbrev-ref HEAD`
  (a detached HEAD prints `HEAD` and is shown as `detached*`); the top bar's `*` after the branch means
  that `git status --porcelain` lists the file, independent of unsaved changes in the buffer; `git cat-file -p :<rel>` retrieves the indexed blob; `similar`
  computes a line-level diff against the current buffer; the existing hunk-to-mark rules (a `-` line with
  no later `+` in the same hunk is a deletion mark; a `+` line is a modification when a `-` precedes it in
  the hunk, otherwise an addition) are ported 1:1. The stat-based fingerprint (HEAD content and ref target,
  last 20 bytes of the index, stat of the file/index/`logs/HEAD`/packed-refs/config/info-exclude/mailmap,
  and every `.gitignore` from the file's directory up to the git directory) avoids spawning `git` when
  nothing could have changed.
- **Idle behaviour** (Requirement 8.3): the UI thread blocks on its channel when there is nothing to do;
  the Background worker's 1-second tick only performs a cheap `stat()` unless the fingerprint or mtime
  indicates a refresh is due; `git` subprocesses run only on fingerprint change or the 10-second fallback.
- **Crates** (exact versions pinned in `Cargo.toml`, `Cargo.lock` committed, toolchain pinned in
  `rust-toolchain.toml`): `crossterm`, `ropey`, `unicode-segmentation`, `unicode-width`, `memchr`,
  `syntect` (features: `onig`, `parsing`, `dump-load`; `dump-create` as a build dependency), `two-face`
  (runtime and build dependency), `similar`, `lexopt`, `libc`, `bzip2`, `serde-pickle` (legacy Paint_File
  import); dev dependencies: `tempfile`, `proptest`, `insta`, `criterion`.

## Components and Interfaces

### `crates/igel`

| Module | Responsibility |
|---|---|
| `terminal` | Raw mode, alternate screen, mouse mode (`?1002h`+`?1006h` only, never `?1003h`), bracketed paste, title set/reset, panic hook that restores the terminal, italic suppression on `TERM=screen*`. |
| `event` | Input thread reading `Crossterm` events onto a channel; a cloneable `AppHandle` lets other threads post events or request invalidation; the event loop drains pending events, merges consecutive wheel events, and renders once per drain. |
| `key` | Normalizes `Crossterm` key events into Affe's key model: Ctrl+Space, the three Ctrl+/ encodings (`\x1f`, Ctrl+7, Ctrl+_), Ctrl/Shift combined with Home/End/PageUp/PageDown, F1–F12; Alt+Home/Alt+End are ignored. |
| `style` | `Style` (foreground, background, bold, italic, reverse, underline, merge), a parser for strings like `"#ccc bg:#333 bold noitalic"`, a stylesheet with hierarchical class lookup (for example `search.current` falling back to `search`), RGB-to-256-colour quantization, and colour-depth detection from `COLORTERM`. |
| `text` | Grapheme iteration and cell width (`unicode-segmentation` + `unicode-width`, emoji-presentation rules: ZWJ sequences and flags are 2 cells, text-presentation emoji are 1 cell, a stray skin-tone modifier adds a 2-cell swatch so a grapheme can be wider than 2 cells, ASCII fast path). |
| `buffer` | The cell grid: one grapheme, width, style, and wide-continuation marker per cell. |
| `render` | Cell-diff renderer: writes only changed cells with minimal escape sequences in one `write`, wrapped in synchronized output; cursor re-sync after wide graphemes. |
| `layout` | `Rect`; `HSplit`/`VSplit` with fixed/fill/conditional children; a float layer for dialogs and cursor-anchored popups. |
| `widget` | The `Widget` trait (`render`, `handle_event -> EventResult`, `is_focusable`, `cursor_position`); the focus manager (Tab/Shift+Tab order per container, a focus stack so modal floats restore the previous focus on close); mouse routing by rectangles recorded during the previous render. |
| `textbuf` | The `Text_Buffer`: `ropey`-backed rope, char-index ↔ (line, col) conversion, grapheme-aware cursor movement, preferred column tracking, selection anchor, revision counter, an edit log (range + line delta) consumed by the Highlighter and Completion_Engine, a read-only flag, and undo/redo (Requirement 9). |
| `widgets::*` | `Label`, `Button`, `Checkbox`, `LineInput` (built on `textbuf`), `Frame`, `Dialog`, `MenuBar`, `ListPopup` (max height 16, scroll offset 1), `ScrollView` (read-only scrollable text). |
| `testing` | `TestBackend`, a virtual screen used by widget and layout tests. |

### `crates/affe`

| Module | Responsibility |
|---|---|
| `cli` | Argument parsing with `lexopt` (optional path, `--headless`, `--print`, `--update`, `-v`/`--version`); version set by `build.rs`: the `AFFE_VERSION` environment variable (release builds), else `git describe --tags`, else `"dev"`. |
| `file` | `check_for_file` (Requirement 12): the directory/unreadable/not-writable/missing-parent/new-file cases; `read_file` (Requirement 13): UTF-8 with Latin-1 fallback, CRLF/CR → LF normalization. |
| `editor::view` | Renders only visible lines with soft wrap, keeps the cursor visible, composes margins and overlays. |
| `editor::commands` | Ports `handlers/keys.py` and `util/text_helper.py` of the Python implementation (git commit `149165e`): auto-pairing/type-over, smart Enter, Tab/Shift+Tab, smart Backspace/Delete, navigation, Ctrl+Up/Down line move, Ctrl+T case toggle, Ctrl+K/Ctrl+/ comment toggle with the fixed prefix table, and the Requirement 10 quirk fixes. |
| `editor::overlays` | Word-under-cursor highlight, whitespace glyphs, tab glyphs, bracket matching, TODO highlighting, selected-newline rendering — computed per visible line only. |
| `highlight::map` | The syntax mapping table (Requirement 5). |
| `highlight::worker` | The incremental highlighter described above (Requirement 42). |
| `highlight::theme` | Monokai Extended theme lookup via `two_face::theme`. |
| `git` | Repository discovery, fingerprinting, branch/dirty/untracked/index queries, diff-mark computation, blame parsing and refresh, restore-from-git. |
| `clipboard` | Backend selection (Wayland, X11, macOS, file fallback) and the Ctrl+X/C/V semantics. |
| `background` | The 1-second tick: file-stat polling and external-change detection, git fingerprint polling. |
| `ui::statusbars`, `ui::find`, `ui::replace`, `ui::menus`, `ui::dialogs` | The toolbars, menu bar, and dialogs described in the requirements, built from Igel widgets. The menu bar is a permanent first row of the root split; F7 moves the focus between it and the editor. |
| `completion` | The incremental word index and ranking described above. |
| `eggs::chess`, `eggs::sunfish`, `eggs::paint`, `eggs::anim` | The four easter eggs (Requirement 3). |

## Data Models

- **`Cell`**: `{ grapheme: SmolStr, width: u8, style: StyleId, is_wide_continuation: bool }` — one terminal
  cell in Igel's buffer.
- **`StyleId`**: an interned `u16` index into a style table shared by a frame; avoids copying full `Style`
  structs per cell.
- **`Rope` / `Text_Buffer`**: wraps a `ropey::Rope` with `{ cursor: CharIdx, selection_anchor:
  Option<CharIdx>, preferred_col: Option<usize>, revision: u64, undo_stack: Vec<UndoGroup>, redo_stack:
  Vec<UndoGroup>, read_only: bool }`. An `UndoGroup` is one or more `Edit { range: Range<CharIdx>, old_text:
  String, new_text: String }` entries plus the cursor/selection before and after the group, applied and
  reverted atomically.
- **`EditLogEntry`**: `{ revision: u64, byte_range: Range<usize>, line_delta: i64 }` — consumed by the
  Highlighter (to shift checkpoints) and the Completion_Engine (to update the word index) without
  rescanning the document.
- **`Span`**: `{ start: usize, end: usize, style: StyleId, is_comment: bool }` — one highlighted run
  produced by the Highlighter for a line.
- **`Checkpoint`**: `{ line: usize, parse_state: syntect::parsing::ParseState, highlight_state:
  syntect::highlighting::HighlightState }`.
- **`GitMark`**: `enum { Added, Modified, Deleted }`, keyed by buffer line number; `GitFingerprint`: the
  concatenated byte sources listed above, compared to detect when a `git` subprocess call is warranted.
- **`BlameLine`**: `{ hash: [u8; 20], author: String, author_time: SystemTime, summary: String }`; the
  all-zero hash represents an uncommitted line.
- **`CompletionIndex`**: `BTreeMap<(String, String), u32>` (key: lower-cased word and word; value:
  occurrence count), updated per `EditLogEntry`.
- **`ClipboardBackend`**: `enum { Wayland, X11, MacOs, File }`, selected once at startup from the detected
  session type and available executables.
- **`PaintDocument`**: `{ width: u16, height: u16, cells: Vec<Cell2D> }` where `Cell2D = { color: Color,
  glyph: char }`; serialized with a new versioned format; legacy `.paint` files are read best-effort via
  `serde-pickle`.

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a
system—essentially, a formal statement about what the system should do. Properties serve as the bridge
between human-readable specifications and machine-verifiable correctness guarantees.*

Affe mixes pure, input-varying logic (the `Text_Buffer` editing core, comment-toggle prefix selection, the
syntax mapping table, completion ranking, clipboard-file round trips, the whitespace/save-stripping rules,
and the git hunk-to-mark derivation) with infrastructure and UI concerns (terminal rendering bytes, mouse
timing, menu wiring, dialog focus, background polling cadence) that are better covered by unit,
integration, snapshot, and benchmark tests. Property-based testing is applied to the former; the latter are
covered under Testing Strategy below.

### Property 1: Typed-character grouping forms exactly one undo step

For any sequence of consecutive printable-character insertions with no intervening cursor jump or other
command, undoing once after the sequence SHALL restore the `Text_Buffer` to its state immediately before
the first insertion in the sequence.

**Validates: Requirements 9.1**

### Property 2: Non-typing edits are individually undoable

For any sequence of non-typing edit commands (for example, delete selection, paste, indent), undoing once
after each command SHALL restore the `Text_Buffer` to its state immediately before that command,
regardless of how many such commands preceded it.

**Validates: Requirements 9.2**

### Property 3: Navigation never clears the redo stack

For any `Text_Buffer` with a non-empty redo stack, applying any sequence of cursor-movement or
selection-only operations (no text edit) SHALL leave the redo stack unchanged, and redoing afterward SHALL
still reproduce the edit that was undone.

**Validates: Requirements 9.3**

### Property 4: Any edit clears the redo stack

For any `Text_Buffer` with a non-empty redo stack, applying any text edit SHALL result in an empty redo
stack.

**Validates: Requirements 9.4**

### Property 5: Undo/redo round trip is the identity

For any `Text_Buffer` and any sequence of edits applied to it, undoing the entire sequence and then redoing
the entire sequence SHALL produce a `Text_Buffer` with content, cursor position, and selection state equal
to the state immediately after the original sequence was applied.

**Validates: Requirements 9.1, 9.2**

### Property 6: Bracket and quote auto-pairing inserts exactly the matching character

For any cursor position satisfying the auto-pair condition (surrounding whitespace/line-edge for quotes;
whitespace/line-edge/matching-pair/non-matching-closer for brackets) and any supported opening character,
typing that character SHALL insert it followed immediately by its matching closing character, with the
cursor positioned between the two.

**Validates: Requirements 16.1, 16.2**

### Property 7: Type-over consumes the following duplicate closer

For any cursor immediately followed by a closing character, typing that same closing character SHALL move
the cursor past it without inserting a duplicate character into the `Text_Buffer`.

**Validates: Requirements 16.3**

### Property 8: Typing while a selection is active replaces it

For any non-empty selection and any printable character, typing that character SHALL result in a
`Text_Buffer` where the selected range is replaced by that single character and the selection is cleared.

**Validates: Requirements 16.4**

### Property 9: Tab indents every line of a multi-line selection by exactly 4 spaces

For any `Text_Buffer` and any selection spanning two or more lines, pressing Tab SHALL increase the
indentation of every touched line by exactly 4 space characters and SHALL leave the number of lines
unchanged.

**Validates: Requirements 18.1**

### Property 10: Tab/Shift+Tab are inverses on a single indent level

For any line whose leading whitespace is a multiple of 4 spaces, pressing Tab (with no selection) and then
Shift+Tab (with no selection) SHALL restore the line's original leading whitespace.

**Validates: Requirements 18.2, 18.4**

### Property 11: Shift+Tab never removes more than the shared minimum indentation

For any `Text_Buffer` and any selection spanning two or more non-empty lines, pressing Shift+Tab SHALL
remove no more leading whitespace from any touched line than the minimum leading-whitespace count among
those lines, and SHALL remove at most 4 spaces per line.

**Validates: Requirements 18.3**

### Property 12: Backspace on a matching pair deletes both characters atomically

For any cursor positioned directly between a matching bracket or quote pair with nothing selected,
pressing Backspace SHALL remove both characters of the pair in one undo step and leave the cursor at the
position where the pair started.

**Validates: Requirements 19.2**

### Property 13: Insert-then-delete round trip is the identity

For any `Text_Buffer` content and cursor position, and any string inserted at the cursor, immediately
deleting the same number of characters that were inserted (via the matching number of Backspace
presses) SHALL restore the original `Text_Buffer` content.

**Validates: Requirements 19.1, 19.4, 19.5, 19.6**

### Property 14: Word navigation partitions the line into word/non-word runs

For any line of text and any starting cursor column, repeatedly applying Ctrl+Right until the end of the
line SHALL visit exactly the boundaries between maximal runs of word characters and maximal runs of
non-word characters, in left-to-right order, and applying Ctrl+Left from the end SHALL visit the same
boundaries in reverse.

**Validates: Requirements 21.1**

### Property 15: Moving a line up then down is the identity

For any `Text_Buffer` with at least 2 lines and any line not at a document boundary, moving that line (or
the current selection of lines) up with Ctrl+Up and then down with Ctrl+Down SHALL restore the original
line order and leave the cursor column unchanged.

**Validates: Requirements 21.3**

### Property 16: Select-all then collapse selects and spans the whole document

For any non-empty `Text_Buffer`, pressing Ctrl+A SHALL select a range whose start is the beginning of the
document and whose end is the end of the document.

**Validates: Requirements 22.8**

### Property 17: Cut removes exactly the clipboard content from the buffer

For any `Text_Buffer` and any non-empty selection, cutting SHALL result in a `Text_Buffer` equal to the
original with the selected range removed, and SHALL set the clipboard content equal to the text that was
removed.

**Validates: Requirements 22.1, 22.2, 22.3**

### Property 18: Copy leaves the buffer unchanged

For any `Text_Buffer` and any selection or current line used by Ctrl+C, copying SHALL leave the
`Text_Buffer` content equal to its content before the copy, and SHALL set the clipboard content equal to
the copied text.

**Validates: Requirements 22.4, 22.5**

### Property 19: Paste inserts exactly the clipboard content

For any `Text_Buffer`, any cursor position or selection, and any clipboard content, pasting SHALL result
in a `Text_Buffer` where the selected range (or the empty range at the cursor) is replaced by exactly the
clipboard content, with CRLF and CR sequences normalized to LF.

**Validates: Requirements 22.6, 22.7**

### Property 20: Undo restores the pre-cut buffer exactly

For any `Text_Buffer`, cutting a selection and then undoing once SHALL restore the `Text_Buffer` content,
cursor, and selection to their state immediately before the cut.

**Validates: Requirements 22.1, 9.2**

### Property 21: Word selection selects exactly the word under the cursor

For any line of text and any cursor position on a word character, pressing Ctrl+W with no active selection
SHALL select exactly the maximal run of word characters containing the cursor position.

**Validates: Requirements 24.1**

### Property 22: Case toggle is an involution on uppercase text and idempotent otherwise

For any selected or word text that is entirely uppercase, toggling case twice SHALL restore the original
text. For any selected or word text that is not entirely uppercase, toggling case once SHALL produce text
that is entirely uppercase.

**Validates: Requirements 24.3**

### Property 23: Comment toggle round trip is the identity

For any line of text (including multi-line selections) and the comment prefix/suffix determined by the
file's extension, toggling the comment on and then toggling it off SHALL restore the original line content
exactly, for every extension mapped in Requirement 25.3.

**Validates: Requirements 25.1, 25.2, 25.3**

### Property 24: `.php` comment toggle never inserts a suffix

For any line in a file with a `.php` extension, toggling the comment on SHALL produce a line starting with
`//` at the original indentation and SHALL NOT append any `*/`-style suffix.

**Validates: Requirements 10.1**

### Property 25: Multi-line uncomment mode depends only on non-blank lines' own indentation

For any multi-line selection where every non-blank line, after its own leading indentation, starts with
the file type's comment prefix, toggling the comment SHALL uncomment every such line; if any non-blank
line does not start with the prefix after its own indentation, toggling SHALL comment every selected line
instead.

**Validates: Requirements 10.6**

### Property 26: Replace All never interprets backslashes as escapes

For any document text and any replacement string containing backslash characters, Replace All SHALL insert
the replacement string into the document as a literal, byte-for-byte match of the replacement string at
every occurrence of the search text.

**Validates: Requirements 10.4, 33.2**

### Property 27: Find then Replace All removes every occurrence of the search text

For any document text and any non-empty search string present one or more times, after Replace All with a
replacement string that does not itself contain the search string, the resulting document SHALL contain
zero occurrences of the search string.

**Validates: Requirements 33.2**

### Property 28: Syntax mapping is a total, deterministic function of the file name and first line

For any file name and first line of content, the syntax mapping table SHALL select exactly one syntax,
and SHALL select the same syntax for the same inputs on every evaluation.

**Validates: Requirements 5.1, 5.2, 5.3, 5.4**

### Property 29: Yocto content check selects INI exactly when a bracketed section line is present

For any file whose name matches the Yocto suffix rule, the syntax mapping table SHALL select the INI syntax
if and only if at least one line, after trimming whitespace, matches the pattern `[...]`.

**Validates: Requirements 5.2**

### Property 30: TextWithComment classifies exactly the documented comment spans

For any line of text, TextWithComment SHALL classify the substring matching `^#.*$` or the substring
matching `(?<=[ \t])#.*$` as a comment span, and SHALL NOT classify `text#foo` or `text# foo` as containing
a comment.

**Validates: Requirements 42.1, 42.2**

### Property 31: Incremental highlighting equals full re-highlighting

For any document and any sequence of edits applied to it, the spans produced by the incremental
highlighter for the final document state SHALL equal the spans produced by highlighting that final
document state from scratch.

**Validates: Requirements 42.3**

### Property 32: Completion candidates always have the query as a prefix or subsequence

For any document, any prefix typed before the cursor, and the resulting ranked completion list, every
candidate word in a prefix-match tier SHALL start with the prefix (case-sensitively or
case-insensitively, per tier), and every candidate in the subsequence tier SHALL contain the prefix's
characters as a case-insensitive subsequence.

**Validates: Requirements 36.2**

### Property 33: Accepting a completion replaces exactly the typed prefix

For any document, cursor position, and accepted completion candidate, the resulting document SHALL equal
the original document with the word-character run immediately preceding the cursor replaced by the
candidate word, and no other part of the document changed.

**Validates: Requirements 36.3**

### Property 34: File-backend clipboard round-trips arbitrary text

For any string (including empty, multi-line, and non-ASCII text), writing it to the file-based clipboard
backend and then reading it back SHALL produce the original string.

**Validates: Requirements 37.4**

### Property 35: Saving strips trailing whitespace only on lines eligible for stripping

For any document and any per-line "eligible for stripping" classification (tracked-and-unchanged lines are
not eligible; all lines of an untracked file are eligible), saving SHALL remove trailing whitespace from
every eligible line and SHALL leave every non-eligible line's trailing content unchanged.

**Validates: Requirements 41.2, 41.3**

### Property 36: Saving ensures a single trailing newline unless the last line is git-unchanged

For any document, saving SHALL result in file content ending with exactly one newline character, unless
the last line is unchanged relative to the git index, in which case the original trailing-newline state is
preserved.

**Validates: Requirements 41.4**

### Property 37: Save round trip preserves content for a read-write file

For any document content written to a writable, non-read-only file, reading the file back immediately
after save (before any further edits) SHALL produce content equal to the saved document, decoded as UTF-8
with LF line endings.

**Validates: Requirements 41.5, 13.1, 13.3**

### Property 38: Git hunk classification matches a direct diff recomputation

For any pair of (indexed content, current buffer content) line sequences, the set of `Added`, `Modified`,
and `Deleted` marks produced by the hunk-to-mark rules SHALL equal the set produced by independently
classifying each line of a freshly computed `similar` line diff using the same rules.

**Validates: Requirements 29.1, 39.4**

## Error Handling

- **File I/O errors** (missing file, permission denied, directory instead of file): handled explicitly by
  `check_for_file` (Requirement 12) before the Editor opens; each case produces a specific exit code or
  user-facing prompt rather than a panic or a generic error message.
- **Decoding errors**: `read_file` falls back from UTF-8 to Latin-1 (Requirement 13.2); a background re-read
  that fails to decode is skipped for that cycle rather than surfaced as an error (Requirement 38.3).
  Latin-1 decoding cannot itself fail, so this path has no further error state.
- **Clipboard backend failures**: a failing clipboard command (missing executable, non-zero exit, I/O
  error) causes the Clipboard_Manager to fall back to the file-based backend rather than losing the copied
  text; the startup clipboard-tool check reports a hint and exits with status 1 rather than silently
  degrading mid-session (Requirement 37.5).
- **Git subprocess failures**: `git` commands run without a shell, with `stderr` discarded; a missing `git`
  executable yields exit code 127. Blame failures due to an untracked file surface as a dedicated error
  dialog (Requirement 40.2); other blame failures retry on the next Background_Worker tick
  (Requirement 40.3) rather than being surfaced immediately, since a single transient failure should not
  interrupt editing.
- **Git checkout failures** (Requirement 35.3): a failed `git checkout --` reports an error dialog; an
  untracked-file restore attempt reports a distinct error dialog rather than reusing the generic checkout
  failure message, matching the two distinct Python error dialogs.
- **External change conflicts** (Requirement 38.4): detected conflicts are never auto-resolved; the
  Dialog_Manager always presents the choice between "Ignore" and "Reload from disk" to the user.
- **Legacy Paint_File import failures** (Requirement 3.5): `serde-pickle` import of a pre-rewrite `.paint`
  file is best-effort. The import runs during startup validation, before Igel initialises the terminal. If
  it fails, Affe prints an error message naming the file to standard error and exits with status 1 without
  ever entering the alternate screen, so no empty or corrupted canvas is shown.
- **Sunfish licence** (Requirement 3.6): the Sunfish_Engine is compiled into every release build with no
  feature gate. Licence compatibility with Affe's MIT licence is an accepted open risk, not a release gate.

### Comment prefix table

The comment toggle (Requirement 25) matches the lowercased path against these lists in this order. The
table is a tweaked version of the Python lists: `.php` loses its `*/` suffix (quirk fix), `.scss`/`.less`/
`.sass` use `//` (valid in all three) while plain `.css` keeps `/* */`, `.sql` uses `--` instead of a block
comment, Markdown uses an HTML comment instead of `#` (which would create a heading), and common
languages missing from the Python lists are added.

| Prefix | Suffix | Lowercased path ends in |
|---|---|---|
| `//` | none | `.c .h .cpp .hpp .cc .hh .c++ .h++ .cp .cxx .hxx .ino .java .groovy .gradle .cs .go .php .js .jsx .mjs .cjs .ts .tsx .rs .kt .kts .swift .scala .dart .zig .proto .plantuml .puml .pu .scss .less .sass jenkinsfile` |
| `/*` | `*/` | `.css` |
| `<!--` | `-->` | `.xml .html .htm .xhtml .launch .svg .xsl .xslt .xsd .md .markdown` |
| `%` | none | `.tex .sty .cls .bib .aux .toc .ps .erl .hrl` |
| `--` | none | `.sql .lua .hs .elm .ada .adb .ads` |
| `REM` | none | `.bat .cmd` |
| `;` | none | `.ahk .lisp .lsp .el .clj .cljs .scm .rkt` |
| `#` | none | everything else |

`.plantuml`, `.puml` and `.pu` keep `//` because the syntax mapping highlights them as Objective-C, so
`//` renders as a comment there.
- **Panics in the terminal UI**: Igel installs a panic hook that restores the terminal (disables raw mode,
  leaves the alternate screen, disables mouse capture) before the default panic output is printed, so a
  panic never leaves the user's terminal in a broken state.

## Testing Strategy

**Unit tests** cover specific examples and edge cases that are awkward to express as universal properties:
CLI argument parsing (Task 1); `check_for_file` cases (Task 8); key-event normalization and the
double-click detector (Task 4); widget and layout snapshots via `insta` and `TestBackend` (Task 6, Task 7);
menu/dialog wiring and tab order (Task 17, Task 19); margin geometry edge cases such as empty-document
scrollbar rendering (Task 9); mouse synthetic-event scenarios (Task 13); clipboard backend selection logic
per platform (Task 12); background external-change and git-fingerprint ported test cases (Task 20, Task
21, Task 22); chess legal-move and mate-in-1 cases and Bresenham/flood-fill geometry for paint (Task 23,
Task 24). Where the Rust port was checked against the Python implementation (Sunfish search tables, paint
drawing tools and sessions, the Mind = Blown frames), the comparison runs against golden files generated
from Python commit `149165e` and stored in `crates/affe/tests/fixtures/`; no Python is needed at test time.

**Property tests** cover the universal properties listed above, each implemented as a single
property-based test using the `proptest` crate, configured for a minimum of 100 cases per property, and
each tagged with a comment in the form `Feature: affe-rust-rewrite, Property N: <property text>` referencing
the design property it validates.

**Integration tests** cover behaviour that depends on external processes or the file system end-to-end:
real `git` repositories created in temporary directories for diff-mark and blame ported tests (Task 21,
Task 22); actual file save round trips against the file system (Task 8, Task 41-related tasks); the
`--print` command against real files (Task 14).

**Benchmarks**: a `criterion` suite (Task 25) measures frame render time, keystroke-to-render latency at
end-of-file on a 100,000-line file, totally and for completion suggestion latency, and find-match counting
latency, to verify the performance targets in Requirement 8. A hidden `--exit-after-first-frame` flag
supports a startup-timing test in CI with a generous threshold.

**Not covered by property-based testing** (per the design's applicability assessment): terminal byte-level
rendering correctness beyond "only changed cells are written" (covered by `TestBackend` unit tests),
mouse/keyboard timing thresholds (covered by unit tests with a fake clock), menu and dialog wiring
(covered by snapshot and interaction unit tests), background polling cadence (covered by unit tests with a
fake clock), and the easter eggs' visual presentation (covered by unit tests and manual demo verification
per task).
