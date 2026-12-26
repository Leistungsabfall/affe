# Implementation Plan: Affe Rust Rewrite

## Overview

Convert the feature design into a series of prompts for a code-generation LLM that will implement each
step with incremental progress. Each task builds on the previous tasks and ends with wiring things
together; there is no hanging or orphaned code that is not integrated into a previous step. Tasks are
listed in build order: `crates/igel` primitives first, then `crates/affe`'s minimal editor, then
progressively more editor behaviour, then highlighting, then integrations (git, clipboard, mouse, menus),
then easter eggs, then performance gates and cutover.

## Tasks

- [x] 1. Workspace skeleton, CLI, CI
  - Objective: Create the Cargo workspace (`crates/igel` lib, `crates/affe` bin), pin the toolchain, and
    add a CI workflow.
  - Guidance: Add `.github/workflows/tests.yml` running `cargo fmt --check`, `cargo clippy -- -D warnings`,
    and `cargo test` on Ubuntu and macOS. Port CLI argument parsing with `lexopt` (optional path,
    `--headless`, `--print`, `--update`, `-v`/`--version`); resolve the version in
    `build.rs` from `AFFE_VERSION`, else `git describe --tags`, else `"dev"`. Leave the existing Python code and its CI
    workflows untouched.
  - Tests: CLI parsing unit tests covering each flag and the no-flags case.
  - Demo: `cargo run -p affe -- -v` prints `dev`; `cargo run -p affe -- --help` lists all flags.
  - _Requirements: 2.3, 4.1, 12.1_

- [x] 2. Igel text width & styles
  - Objective: Implement grapheme iteration with cell width and the style system.
  - Guidance: Combine `unicode-segmentation` and `unicode-width` with emoji presentation rules (ZWJ
    sequences and flags are 2 cells, text-presentation emoji are 1 cell, ASCII fast path). Implement
    `Style` (foreground, background, bold, italic, reverse, underline, merge), a parser for strings like
    `"#ccc bg:#333 bold noitalic"`, a stylesheet with hierarchical class lookup (for example
    `search.current` falling back to `search`), RGB-to-256-colour quantization, and colour-depth detection
    via `COLORTERM`.
  - Tests: Width test cases ported from `test/test_emoji_width.py`; style parsing, merging, and
    quantization unit tests.
  - Demo: An example binary that prints grapheme widths for a set of sample strings.
  - _Requirements: 2.2_

- [x] 3. Igel cell buffer, diff renderer, terminal
  - Objective: Build efficient full-screen frame rendering.
  - Guidance: Implement the cell grid (one grapheme, width, style, and wide-continuation marker per
    cell). Implement the diff renderer that writes only changed cells with minimal cursor and SGR escape
    sequences in a single write, wrapped in synchronized output (DEC mode 2026); re-synchronize the
    cursor after wide graphemes. Implement terminal setup: raw mode, alternate screen, mouse mode
    `?1002h` + `?1006h` only, bracketed paste, title set/reset, a panic hook that restores the terminal,
    and italic suppression when `TERM` starts with `screen`. Implement `TestBackend` with a virtual
    screen.
  - Tests: Only-changed-cells-are-emitted test; wide-character overwrite test; style continuity test;
    identical-frame produces zero output bytes.
  - Demo: A `hello` example showing a styled box that redraws correctly on resize and exits on `q`.
  - _Requirements: 2.1, 2.2, 11.2, 11.3_

- [x] 4. Igel event loop, keys, mouse
  - Objective: Implement input routing with event coalescing.
  - Guidance: Run an input thread that reads `Crossterm` events onto a channel; provide a cloneable
    `AppHandle` so other threads can post user events or request invalidation. The event loop drains all
    pending events, merges consecutive wheel events, and renders once per drain if invalidated. Normalize
    `Crossterm` key events into Affe's key model, including Ctrl+Space, the three Ctrl+/ encodings
    (`\x1f`, Ctrl+7, Ctrl+_), Ctrl/Shift combined with Home/End/PageUp/PageDown, F1–F12, and ignoring
    Alt+Home/Alt+End. Implement mouse down/up/drag/wheel handling with timestamps and a double-click
    detector (0.3 second window).
  - Tests: Key normalization unit tests for each encoding; double-click detector unit tests; event
    coalescing test using a fake event source.
  - Demo: A `keylog` example that shows events live and stays at approximately 0% idle CPU.
  - _Requirements: 11.4, 27.4, 27.6, 27.7_

- [x] 5. Igel `TextBuffer` (editing core)
  - Objective: Implement the rope-based editable buffer shared by the Editor and single-line input
    widgets.
  - Guidance: Build on `ropey`. Implement char-index-to-(line, col) conversion, grapheme-aware cursor
    movement, preferred-column tracking, a selection anchor, a revision counter, and an edit log (range
    plus line delta) for workers; include a read-only flag. Implement undo/redo that stores operations
    plus the cursor and selection before and after each group, groups consecutive typed characters until
    a cursor jump or another command occurs, never clears the redo stack on navigation alone, and clears
    the redo stack on any edit.
  - Tests: Emoji cursor-movement cases ported from the Python test suite (for example, Right at the end of
    a flag sequence); undo-grouping unit tests; redo-survives-navigation unit tests.
  - Demo: The test suite passing, plus a small REPL example exercising inserts, deletes, and undo/redo.
  - _Requirements: 9.1, 9.2, 9.3, 9.4_

- [x] 6. Igel layout, widget tree, focus, hit-testing
  - Objective: Implement the UI composition primitives.
  - Guidance: Implement `Rect`; `HSplit`/`VSplit` with fixed/fill/conditional children; a float layer for
    dialogs and cursor-anchored popups. Implement the `Widget` trait (`render`, `handle_event ->
    EventResult`, `is_focusable`, `cursor_position`); a focus manager with Tab/Shift+Tab order per
    container and a focus stack so that modal floats restore the previously focused widget when they
    close; mouse routing by rectangles recorded during the previous render.
  - Tests: `TestBackend` tests for layout sizing, focus cycling, modal focus capture and restore, and
    hit-testing.
  - Demo: An example with two panes and a toggleable float.
  - _Requirements: 14.5, 14.6, 34.1_

- [x] 7. Igel widgets
  - Objective: Implement `Label`, `Button`, `Checkbox`, `LineInput`, `Frame`, `Dialog`, `MenuBar`,
    `ListPopup`, and `ScrollView`.
  - Guidance: Build `LineInput` on `TextBuffer` (selection, Ctrl+A, undo, clipboard via a trait).
    Implement `Dialog` (title, body, buttons, an Esc-close callback, Left/Right/Tab movement between
    buttons). Implement `MenuBar` (menus, separators, disabled items, mutable item text, keyboard and
    mouse activation). Implement `ListPopup` (max height 16, scroll offset 1). Implement `ScrollView`
    (read-only text with a scrollbar, PgUp/PgDn scrolling).
  - Tests: `insta` snapshot tests and interaction tests for each widget.
  - Demo: A `gallery` example displaying all widgets.
  - _Requirements: 14.6, 35.1, 35.4_

- [x] 8. Affe minimal end-to-end editor
  - Objective: Open, edit, save, and quit a file.
  - Guidance: Port `check_for_file` for all documented cases (no path argument, directory, unreadable,
    not writable, missing parent directory, new file). Read files as UTF-8 with a Latin-1 fallback,
    normalizing CRLF/CR to LF. Implement `EditorView` rendering only visible lines with soft wrap,
    keeping the cursor visible; implement basic typing, arrow movement, Backspace, Enter, Home/End, and
    PgUp/PgDn. Implement Ctrl+S save (UTF-8, LF, in place, preserving inode and permissions; full
    git-aware whitespace/newline rules follow in Task 21). Implement the Esc-with-unsaved-changes dialog
    offering "Go back", "Save & Exit", and "Exit without saving". Implement the top and bottom status
    bars (path, `*`, `[READ-ONLY]`, row:col, status emoji) and set/restore the terminal title.
  - Tests: `check_for_file` case tests; save round-trip tests; view rendering snapshot tests.
  - Demo: `cargo run -p affe -- notes.txt` lets a user edit, save, and exit.
  - _Requirements: 12.1, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7, 13.1, 13.2, 13.3, 13.4, 14.1, 14.2, 15.1, 15.5, 23.3, 26.1, 35.1_

- [x] 9. Line numbers & scrollbar margins
  - Objective: Implement the line-number margin and the scrollbar margin.
  - Guidance: Implement the line-number margin with width `max(3, digits(line_count) + 2)`, a
    right-justified number per line, a distinct style for the current line, and `↳` in bold on wrapped
    continuation rows. Implement the scrollbar margin (1 column, no arrows) with the thumb geometry
    described in the design, rendering nothing for empty content.
  - Tests: Cases ported from `test/test_scrollbar_margin.py`; line-number rendering snapshot tests.
  - Demo: Scrolling a long file shows correct line numbers and a correctly positioned scrollbar thumb.
  - _Requirements: 28.1, 28.2, 28.3, 28.4, 28.5, 28.6_

- [x] 10. Navigation & selection commands
  - Objective: Implement all cursor and selection movement behaviour.
  - Guidance: Implement arrow-key selection collapse; Shift+arrow selection start/extend with anchor-based
    clearing; Shift+Home/End re-anchoring; Ctrl+Left/Right word-class jumps with Shift-extension;
    Ctrl+Home/End and Ctrl+PgUp/PgDn; PgUp/PgDn and Shift+PgUp/PgDn (half page); Ctrl+A select all; Ctrl+W
    select word under cursor.
  - Tests: Handler and text-helper tests ported for these commands.
  - Demo: Keyboard navigation and selection behave identically to the current Affe.
  - _Requirements: 20.1, 20.2, 20.3, 20.4, 20.5, 20.6, 20.7, 20.8, 20.9, 20.10, 21.1, 21.2, 22.8_

- [x] 11. Editing commands
  - Objective: Port the editing logic of `src/handlers/keys.py` and `src/util/text_helper.py`.
  - Guidance: Implement auto-pairing and type-over; smart Enter (toolbar/completion routing, selection,
    matching-pair split, trailing-whitespace indent, default indentation preservation); Ctrl+N; Tab and
    Shift+Tab indent/unindent/snap-to-4; smart Backspace and Delete; Ctrl+Up/Down line move; Ctrl+T case
    toggle; Ctrl+K and Ctrl+/ comment toggle using the "Comment prefix table" in the design (a tweaked
    version of the Python lists, with unit tests for every row). Apply the quirk fixes: no `*/`
    suffix for `.php`; Ctrl+/ detection from the decoded key event; multi-line comment-mode detection
    from each selected line's own indentation. Keep the Shift+Tab "leading spaces" branch (cursor behind
    the text of an indented line removes `n % 4` or 4 leading spaces, cursor stays on its character).
  - Tests: Ported handler tests (including the "leading spaces" cases of `test_handle_backtab`), plus
    one regression test per quirk fix.
  - Demo: All README shortcuts work except clipboard, find, and git.
  - _Requirements: 16.1, 16.2, 16.3, 16.4, 17.1, 17.2, 17.3, 17.4, 17.5, 17.6, 17.7, 18.1, 18.2, 18.3, 18.4, 18.5, 19.1, 19.2, 19.3, 19.4, 19.5, 19.6, 21.3, 24.3, 25.1, 25.2, 25.3, 25.4, 25.5, 25.6, 25.7, 25.8, 25.9, 25.10, 10.1, 10.2, 10.5, 10.6_

- [x] 12. Clipboard
  - Objective: Implement system clipboard integration.
  - Guidance: Implement backends for `wl-copy`/`wl-paste` (plus primary selection), `xclip`,
    `pbcopy`/`pbpaste`, and a base64-encoded file fallback with mode 0600. Implement the startup
    clipboard-tool check honoring `--headless` and `AFFE_HEADLESS`. Implement Ctrl+C/Ctrl+X whole-line
    semantics (including the empty-line and no-trailing-newline cases), Ctrl+V, and bracketed-paste
    newline normalization.
  - Tests: File-backend round-trip tests; cut/copy/paste semantics tests.
  - Demo: Copy and paste text between Affe and another application.
  - _Requirements: 22.1, 22.2, 22.3, 22.4, 22.5, 22.6, 22.7, 37.1, 37.2, 37.3, 37.4, 37.5_

- [x] 13. Mouse
  - Objective: Implement full mouse support in the Editor.
  - Guidance: Implement click-to-place-cursor (including margins and the scrollbar area), drag selection,
    mouse-up-without-movement clearing the selection, double-click word/line selection (whole line when
    in the line-number margin), wheel jump-to-edge then accelerated scrolling, and focus-on-click.
  - Tests: Synthetic mouse event tests covering each interaction.
  - Demo: Mouse selection, scrolling, and double-click work in the running editor.
  - _Requirements: 27.1, 27.2, 27.3, 27.4, 27.5, 27.6, 27.7_

- [x] 14. Syntax assets, mapping, `--print`
  - Objective: Implement syntax selection and one-shot whole-file highlighting for `--print`.
  - Guidance: In `build.rs`, start from `two-face`'s `extra_newlines()` syntax set, add the `syntaxes/`
    directory (TextWithComment plus the vendored bat syntaxes for SSH Config, sshd_config, fstab, hosts,
    passwd, group, resolv, syslog, Log, and systemd, from a pinned commit, with their license notices),
    and embed the resulting dump via `include_bytes!`. Wire up the Monokai Extended theme via
    `two_face::theme`. Implement the syntax mapping module following the design's ordered table.
    Implement `--print` to print the highlighted file content to stdout, exiting with status 1 if the
    file is missing.
  - Tests: A port of `test/test_lexer_helper.py` adjusted to the bat syntax set; TextWithComment scope
    tests using the `test/test_lexers.py` input; first-line shebang detection tests.
  - Demo: `affe --print some.py` and `affe --print ~/.ssh/config` print correctly highlighted output.
  - _Requirements: 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 5.1, 5.2, 5.3, 5.4, 5.5, 6.1, 42.1, 42.2, 42.5, 42.6_

- [x] 15. Incremental background highlighter
  - Objective: Provide live highlighting in the Editor within the 5-millisecond keystroke budget.
  - Guidance: Implement the highlighter worker as described in the design: checkpoints every 32 lines,
    viewport-priority parsing, early stop on equal parser state, approximate highlighting for jumps into
    unparsed regions, a 16 KiB long-line cutoff, an `is_comment` flag per span, and re-detection on
    load/save/path-change/first-line-change. Have the Editor merge incoming viewport spans and invalidate
    the UI when results arrive.
  - Tests: A `proptest` equivalence test asserting incremental highlighting equals full re-highlighting
    after random edits; re-detection tests replacing `test/test_update_lexer.py`; `criterion` benches for
    edits at the start and end of a 100,000-line file.
  - Demo: Opening a large file, jumping to the end with Ctrl+End, and typing quickly shows no input lag.
  - _Requirements: 8.2, 8.4, 42.3, 42.4_

- [x] 16. Display overlays
  - Objective: Port the Python rendering processors.
  - Guidance: Implement word-under-cursor highlighting; leading/trailing/multiple-interior whitespace as
    a middle-dot glyph (falling back to a period when unencodable); tab glyphs spanning a 4-column tab
    stop; matching-bracket highlighting within a 5,000-character window; TODO highlighting inside comment
    spans; and selected-newline cell rendering. Compute all overlays per visible line only.
  - Tests: Per-line overlay computation unit tests for each overlay kind.
  - Demo: Visual output matches `res/screenshot.png`.
  - _Requirements: 31.1, 31.2, 31.3, 31.4, 31.5, 31.6_

- [x] 17. Find & Replace
  - Objective: Implement both toolbars with their full documented behaviour.
  - Guidance: Implement Ctrl+F/Ctrl+R; Up (F2), Down (F3), Match Case, and Close for the Find_Toolbar;
    Replace (F4) and Replace All (F5) for the Replace_Toolbar; Enter handling in both; the documented Tab
    order; the no-match style; current-match highlighting; the `(match k of n)` status text via the
    revision-based match cache; close-selects-current-match behaviour; and literal (non-regex) Replace
    All.
  - Tests: Ported find/replace behaviour tests.
  - Demo: Find and replace work correctly in a large file.
  - _Requirements: 15.3, 17.1, 17.2, 32.1, 32.2, 32.3, 32.4, 32.5, 33.1, 33.2, 33.3, 10.4_

- [x] 18. Fuzzy completion
  - Objective: Implement Ctrl+Space completion.
  - Guidance: Maintain the incremental word index described in the design. Implement the existing
    ranking/filtering rules (case-sensitive prefix, case-insensitive prefix, case-insensitive subsequence,
    each sorted case-insensitively). Show the `ListPopup` anchored at the cursor. Update suggestions while
    typing word characters; Tab/Down/Ctrl+Space selects the next suggestion, Shift+Tab/Up the previous,
    and Enter/Esc close the popup.
  - Tests: Ported ranking tests; index-correctness-under-edits tests; a benchmark asserting suggestions
    complete in under 5 milliseconds on a 100,000-line file.
  - Demo: Completion works while editing a large source file.
  - _Requirements: 17.3, 36.1, 36.2, 36.3, 36.4, 36.5_

- [x] 19. Main menu & help dialogs
  - Objective: Implement the always-visible `MenuBar` (File/Edit/View/Help, F7 moves the focus to it
    and back to the editor) with every action wired up.
  - Guidance: Implement the Readme (F12, with its help header), Changelog, License, and third-party
    licenses (including two-face acknowledgements) `ScrollView` dialogs, with their text embedded via
    `include_str!`. Implement the About dialog with the monkey animation driven by an `AppHandle` timer.
  - Tests: Menu navigation snapshot tests; action-dispatch tests for every menu item.
  - Demo: Every documented action is reachable through the menu bar (F7 focuses it).
  - _Requirements: 34.1, 34.2, 34.3, 34.4, 34.5, 3.4, 35.4_

- [x] 20. Background worker & external changes
  - Objective: Implement the 1-second background tick with change-driven work.
  - Guidance: Implement stat-based file-change detection, re-reading on a stat change or every 10
    seconds, skipping while saving or while a dialog is open, and the "Ignore"/"Reload from disk" dialog;
    send UI events only on an actual state change.
  - Tests: A port of `test/test_check_for_external_changes.py`.
  - Demo: Modifying the open file from another terminal shows the external-change dialog.
  - _Requirements: 38.1, 38.2, 38.3, 38.4, 35.2_

- [x] 21. Git diff marks, minimap, branch
  - Objective: Implement inline git integration.
  - Guidance: Implement repository discovery (including `.git` files for worktrees/submodules), the
    fingerprint cache, branch detection (including `detached*`), dirty/untracked detection, indexed-file
    content retrieval, the `similar`-based diff and hunk-to-mark rules, the two-column diff-mark margin
    (including wrapped-row and line-0-deleted rules), the minimap margin, the branch name and dirty `*` in
    the top status bar, and git-aware save (whitespace stripping and trailing-newline rules that respect
    git-unchanged lines).
  - Tests: A port of `test/test_git_helper.py` using real repositories in temporary directories, plus
    diff-mark case tests.
  - Demo: Editing a tracked file shows correct diff marks and minimap updates live.
  - _Requirements: 15.1, 15.2, 29.1, 29.2, 29.3, 29.4, 29.5, 39.1, 39.2, 39.3, 39.4, 41.2, 41.4_

- [x] 22. Git blame & restore
  - Objective: Implement Ctrl+B blame mode and Ctrl+G restore-from-git.
  - Guidance: Implement `git blame --line-porcelain` parsing; the blame margin with hash-derived
    background and luminance-based contrast; reversed-video rendering for uncommitted lines; the "Save to
    refresh…" message while unsaved; the View menu's `[*]`/`[ ]` blame indicator; Esc turning off blame
    mode; the Ctrl+G confirmation dialog; `git checkout --` execution; and the two distinct error dialogs
    (checkout failure, untracked-file restore failure).
  - Tests: Ported blame parsing and refresh tests.
  - Demo: Toggling blame mode and restoring a file from git both work against a real repository.
  - _Requirements: 30.1, 30.2, 30.3, 30.4, 40.1, 40.2, 40.3, 35.3, 34.3_

- [x] 23. Easter eggs I – Mind = Blown & chess
  - Objective: Implement the replace-toolbar easter-egg animation and the chess mini-game.
  - Guidance: Implement the "Mind = Blown" animated dialog, triggered when the find and replace text are
    equal, matches exist, and Match Case is on. Port the `sunfish` chess engine to Rust as the
    Sunfish_Engine, run on a worker thread. Implement the chess UI for paths ending in `chess.py`: 7-wide
    squares with the existing colours, click-click and drag moves, opponent last-move highlighting, easy
    mode with hints, win/loss detection, and exit.
  - Tests: A test confirming 20 legal moves from the starting position; a test confirming the engine
    finds a mate-in-one position; a test confirming no illegal king moves are accepted.
  - Demo: `affe chess.py` opens a playable chess game.
  - _Requirements: 3.1, 3.3_

- [x] 24. Easter eggs II – paint
  - Objective: Implement the paint application for `.paint`/`.paint.txt` files.
  - Guidance: Implement the documented palette and modes (2-wide block brush with Bresenham line drawing,
    flood fill, line, arrow, rectangle, text), a keyboard-driven cursor, paste, undo, and the toolbar.
    Implement a new versioned bzip2-compressed save format. Implement best-effort legacy-pickle import of
    pre-rewrite `.paint` files via `serde-pickle`. Run the legacy import during startup validation,
    before the terminal UI is initialised; if a legacy file cannot be imported, print an error message
    naming the file to standard error and exit with status 1 without entering the TUI.
  - Tests: Bresenham line-drawing tests; flood-fill tests; save/load round-trip tests for the new format;
    a corrupt legacy file prints the error and exits non-zero without entering the TUI.
  - Demo: `affe art.paint` opens the paint application and a drawing can be saved and reloaded.
  - _Requirements: 3.2, 3.5_

- [x] 25. Performance gates
  - Objective: Enforce the documented performance targets in automated checks.
  - Guidance: Consolidate `criterion` benchmarks for frame rendering, keystroke latency at end-of-file on a
    100,000-line file, completion latency, and find match-counting latency. Add a hidden
    `--exit-after-first-frame` flag and a startup-timing test with a generous CI threshold. Add an
    idle-CPU measurement script and document the results.
  - Tests: Benchmarks and timing checks run in CI.
  - Demo: A benchmark report showing every performance target from the design is met.
  - _Requirements: 8.1, 8.2, 8.3, 8.4, 8.5_

- [x] 26. Distribution & cutover
  - Objective: Ship the Rust implementation and remove the Python implementation.
  - Guidance: Implement `--update` using `curl` plus semver comparison. Rewrite the `install` script
    (OS/architecture detection, downloading `affe-<target>.tar.gz`, keeping backup/rollback and PATH
    setup). Update `release.yml` to build Linux x86_64/aarch64 and macOS x86_64/aarch64 artifacts.
    Replace `unit_tests.yml` with a `cargo test`-based workflow. Delete `src/`, `lib/`, `test/`,
    `requirements.txt`, and the remaining Python tooling (the `affe` launcher, `install.sh`, `test.sh`).
    Update `README.md` (prerequisites, highlighting FAQ, known limitations) and `CHANGELOG.md`. Regenerate
    `third-party-licenses.txt`. The Sunfish licence question is not a release gate: the engine ships in
    the binary as decided.
  - Tests: CI passes on the new workflows; a release dry run produces the expected artifacts.
  - Demo: Installing from a local release artifact and running `affe` succeeds.
  - _Requirements: 4.2, 4.3, 4.4, 4.5, 7.1, 7.2_

## Notes

- All 26 tasks match the task breakdown in `docs/rust-rewrite-plan.md` one-to-one, in the same order, with
  the same numbering and titles.
- No task or sub-bullet in this plan is marked optional; every listed test is part of its task's
  required scope.
- Each task's Demo line is its acceptance check: after completing a task, the workspace builds and the
  demo command or scenario works as described.
- The Sunfish engine's licence compatibility with Affe's MIT licence is an accepted open risk (decided by
  the user); it does not block any task, including Task 26.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1"] },
    { "id": 1, "tasks": ["2"] },
    { "id": 2, "tasks": ["3"] },
    { "id": 3, "tasks": ["4"] },
    { "id": 4, "tasks": ["5"] },
    { "id": 5, "tasks": ["6"] },
    { "id": 6, "tasks": ["7"] },
    { "id": 7, "tasks": ["8"] },
    { "id": 8, "tasks": ["9"] },
    { "id": 9, "tasks": ["10"] },
    { "id": 10, "tasks": ["11"] },
    { "id": 11, "tasks": ["12"] },
    { "id": 12, "tasks": ["13"] },
    { "id": 13, "tasks": ["14"] },
    { "id": 14, "tasks": ["15"] },
    { "id": 15, "tasks": ["16"] },
    { "id": 16, "tasks": ["17"] },
    { "id": 17, "tasks": ["18"] },
    { "id": 18, "tasks": ["19"] },
    { "id": 19, "tasks": ["20"] },
    { "id": 20, "tasks": ["21"] },
    { "id": 21, "tasks": ["22"] },
    { "id": 22, "tasks": ["23"] },
    { "id": 23, "tasks": ["24"] },
    { "id": 24, "tasks": ["25"] },
    { "id": 25, "tasks": ["26"] }
  ]
}
```
