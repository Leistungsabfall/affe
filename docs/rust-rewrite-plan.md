# Implementation Plan – affe Rust Rewrite (`igel` TUI + syntect/two-face)

> Historical document. Where it differs from `.kiro/specs/affe-rust-rewrite/` (requirements, design), the
> spec is authoritative. Corrections made while implementing: nine of the ten "missing" bat syntaxes
> (SSH Config, sshd_config, fstab, hosts, passwd, group, resolv, syslog, Log) come from `two-face` and only
> TextWithComment is vendored; systemd unit extensions map to `INI`; the chess egg opens only for the
> path exactly `chess.py`; Up/Down with a selection exit it and move from the cursor. The Python
> implementation was removed in Task 26 and is available at git commit `149165e`.

## Problem Statement
affe (~12k lines of Python, on a heavily patched vendored prompt_toolkit 2.0.9 + pygments 2.21) is slow:
- every keystroke re-lexes the document from line 0 to the last visible line on the UI thread (PygmentsLexer with sync_from_start=True),
- a 1 s background loop re-guesses the lexer on every text change, writes temp files and spawns `diff`, and polls state,
- all rendering is done per cell in Python.

Goal: rewrite affe in Rust with feature parity and a significant performance gain. prompt_toolkit is replaced by a new self-designed TUI library named **`igel`**; pygments is replaced by bat's highlighting stack (syntect + bat's syntax/theme assets via two-face). The custom lexer (TextWithCommentLexer) is ported. Expensive behaviour (lexing the whole document at startup, content-based lexer guessing) may be dropped.

## Requirements (agreed decisions)
1. Highlighting stack: `syntect` + `two-face` (bat's curated syntax and theme sets).
2. `igel` is built on top of `crossterm` (crossterm only for raw mode, input event parsing, output); igel implements everything above: cell buffer + diff rendering, layout, widgets, focus, styling, grapheme width.
3. Port all easter eggs: chess (incl. Rust port of the sunfish engine), paint app (`.paint` / `.paint.txt`), "Mind = Blown" animation, animated About monkey.
4. Replace in place: Cargo workspace at repo root (`crates/igel`, `crates/affe`); delete Python (`src/`, `lib/`, `test/`, …) once parity is reached. `install` script and `--update` download prebuilt binaries per target (linux x86_64/aarch64, macOS x86_64/arm64); release workflow builds them.
5. Syntax selection: prefer bat's dedicated syntaxes; affe's mapping table only adds what bat lacks; `TextWithComment` is ported as custom `.sublime-syntax` and used as fallback for `*.conf`, `config`, `.netrc`, tmux, etc. Content guessing: only syntect's cheap first-line detection (shebangs, `<?xml`, modelines). Pygments-style content scoring (`#include` → C, `<html>` → XML for extension-less files) is dropped.
6. Theme: bat's "Monokai Extended" for syntax; affe's UI colours (from `src/styles/dark.py`, `src/styles/common.py`) are kept.
7. Tests: port the behaviour-critical tests (editing commands, find/replace, syntax mapping, git marks, scrollbar geometry, emoji width) and add new tests where needed. No coverage gate.
8. Performance targets (measured on a 100k-line file): startup to first frame < 50 ms; keystroke-to-render < 5 ms even at end of file; ~0 % CPU when idle (event driven; background only does cheap `stat()` polling). Provide a `criterion` benchmark suite and a startup timing test in CI.
9. Undo: group consecutive typing into one undo step; other commands are one step each; navigation does not clear the redo stack.
10. Fix known quirks (each with a regression test):
    - `.php` comment toggle produces `// … */` → use `//` without suffix.
    - Esc-queue length hack (any 4/6-byte queue toggles comment) → detect Ctrl+/ via proper key events.
    - Ctrl+C on last line without trailing newline modifies the buffer → copy `line + "\n"` to clipboard without touching the buffer.
    - Replace All interprets backslashes in replacement as regex escapes → insert replacement literally.
    - Multi-line comment detection uses the cursor line's indentation → check each selected line after its own indentation; blank lines are ignored for detection.
11. igel architecture: "whatever is faster" → retained widget tree + immediate drawing on invalidation + cell-diff renderer (see design).
12. The TUI library is named `igel`, short for "instant graphical elements library" (not `tui`).

Assumptions (decided, may be revisited):
- Platforms: Linux and macOS only (as today).
- Git data via the `git` CLI in a background thread; inline diff computed in-process with the `similar` crate (no temp files / `diff`).
- Colour output: 24-bit when `COLORTERM` is `truecolor`/`24bit`, otherwise quantized to 256 colours.
- syntect regex engine: Oniguruma (`onig`, as bat; fancy-regex would exclude some syntaxes).
- Exact dependency versions pinned in Cargo.toml, `Cargo.lock` committed; toolchain pinned in `rust-toolchain.toml` (current stable).

## Background (findings from the Python code)

### Overall structure
- Startup (`src/main.py`): CLI (`path`, `--headless`, `--print`, `--update`, `-v/--version`), clipboard-tool check on Linux (unless `--headless` / `AFFE_HEADLESS`), `check_for_file` (no path → version + "I need a file to open", exit 0; directory → exit 1; unreadable & not root → hint, exit 1; not writable & not root → prompt, Enter continues read-only / Ctrl+C exits; missing parent dir → suggest `mkdir -p`, exit 1; new file → create/delete writability test). Terminal title `\033]0;affe: <basename>\007`, reset on exit.
- `read_file`: UTF-8, fallback latin1; universal newlines (CRLF/CR → LF); missing file → `''`.
- Layout: MenuBar always visible as the top row (F7 moves the focus between it and the editor); top status bar; text area (left margins: git blame, line numbers; 2-col git prefix; right margins: scrollbar, git minimap; soft wrap on); find toolbar; replace toolbar; bottom status bar (left: ` Esc = Exit | F7 = Menu | F12 = Readme`, right: `{info} {row+1:>5}:{col+1:<3} {emoji} `). Dialogs as floats; completion popup at cursor (max height 16, scroll offset 1).
- Status top: ` <file_path>` + `*` if unsaved + bold ` [READ-ONLY]` + ` (<branch>)` (#0ff) + `*` (#f00) if dirty. Bottom-right info: with find bar shown: `''`/`(no matches)`/`(1 match)`/`(n matches)`/`(match k of n)`; else `(selected chars: N, lines: M)` when selection.
- Random status emoji from 🐵🙈🙉🙊🐒🦍🦧🍌.

### Key bindings (all custom; behaviour to port)
- Printable chars → `handle_char`: auto-pairing for `[] () {} "" ''` (quote pair only if whitespace/edge on both sides; opening bracket pairs if next char is whitespace/end, or cursor between matching pair, or next char is a non-matching closing bracket); type-over of closing char equal to next char; typing replaces selection.
- Enter: find bar → next match (excluding current); replace bar → replace; completion active → close; selection → cut + newline; between matching pair → `\n` + indent+4 + `\n` + indent with cursor in the middle; spaces after cursor → `\n` + leading indent; else newline keeping indentation.
- Ctrl+N: end of line + newline with current indentation.
- Tab: toolbar → focus next; completion → next; selection → indent all touched lines by 4 spaces (selection re-established from col 0 of first line to end of last line, direction kept); else insert 4 spaces (never a tab char).
- Shift+Tab: toolbar → focus prev; completion → prev; selection → unindent by `min(4, min indentation of non-empty lines)`; else remove `n%4` (or 4) spaces before cursor, else spaces after cursor (4 if ≥4 else n%4), else (cursor behind text of an indented line) remove `n%4` (or 4) leading spaces from the line start, where `n` is the leading-space count up to the cursor, keeping the cursor on its character.
- Backspace: toolbar → delete 1; selection → delete; between matching pair → delete both; whitespace-only line with spaces before cursor → remove `n%4` (or 4); else delete 1.
- Delete: selection → delete; else delete 1 after cursor (nothing if menu focused).
- Arrows: completion active → Up/Down navigate; with selection Left/Right collapse to start/end; Up/Down keep preferred column.
- Shift+Arrows: start/extend selection (only if text non-empty); selection clears if cursor returns to anchor.
- Ctrl+Left/Right: move by `\w` vs non-`\w` class (whitespace and punctuation same class); extends selection if active.
- Ctrl+Up/Down: move current line / selected lines up/down; keep column; re-create selection shifted.
- Home/End: exit selection, absolute start/end of line. Ctrl+Home/Ctrl+PgUp, Ctrl+End/Ctrl+PgDn: document start/end.
- Shift+Home/End: select to line start (if col>0) / end; with selection re-anchor at max/min selection position and extend to col 0 of first / end of last selected line.
- PgUp/PgDn: exit selection, scroll by window height (count from current row); Shift+PgUp/PgDn: half height.
- Ctrl+X: selection → cut to clipboard; empty line → clipboard `\n`, delete; else cut whole line incl. newline.
- Ctrl+C: selection → copy; empty line → nothing; else copy whole line incl. newline and leave it selected (fixed quirk: no buffer modification on last line).
- Ctrl+V: replace selection with clipboard. Bracketed paste: normalize `\r\n`/`\r` → `\n`.
- Ctrl+A select all; Ctrl+Z/Ctrl+Y undo/redo (also in toolbar fields); Ctrl+S save; Ctrl+Space completion (start / next); Ctrl+F find; Ctrl+R replace; Ctrl+W select word under cursor (nothing if no word or selection exists); Ctrl+T toggle case of selection or word (all upper → lower, else upper; reselect range); Ctrl+K and Ctrl+/ (Ctrl+_, `\x1f`, Ctrl+7) comment toggle; Ctrl+G git restore dialog; Ctrl+B git blame toggle; F7 toggle menu focus; F12 Readme.
- Esc priority: cancel completion → close find/replace bars → turn off git blame → unsaved changes dialog ("Unsaved changes in '<name>'": [Go back] [Save & Exit] [Exit without saving]) → exit.
- Comment toggle prefix by lower-cased path suffix (tweaked table, first match wins): `//` for `.c .h .cpp .hpp .cc .hh .c++ .h++ .cp .cxx .hxx .ino .java .groovy .gradle .cs .go .php .js .jsx .mjs .cjs .ts .tsx .rs .kt .kts .swift .scala .dart .zig .proto .plantuml .puml .pu .scss .less .sass` and names ending in `jenkinsfile`; `/*`/`*/` for `.css`; `<!--`/`-->` for `.xml .html .htm .xhtml .launch .svg .xsl .xslt .xsd .md .markdown`; `%` for `.tex .sty .cls .bib .aux .toc .ps .erl .hrl`; `--` for `.sql .lua .hs .elm .ada .adb .ads`; `REM` for `.bat .cmd`; `;` for `.ahk .lisp .lsp .el .clj .cljs .scm .rkt`; `#` otherwise. Tweaks vs. Python: `.php` loses `*/` (quirk fix), `.scss/.less/.sass` use `//`, `.sql` uses `--`, Markdown uses an HTML comment (`#` would create a heading), plus common languages added. Single line: at indentation, remove prefix (+1 space) and suffix (+1 space) if present, else insert `prefix + ' '` and `' ' + suffix`; cursor moves to start of next line. Multi-line: min indentation over selected lines; mode "uncomment" iff all (non-blank) lines start with prefix after their indentation.
- Word under cursor: trailing `\w` run before cursor (only if char under cursor is `\w` or selection exists) + leading `\w` run after cursor.

### Mouse
- Button-event tracking (1002) + SGR (1006). Click places cursor (also in margins/scrollbar area → that line); drag extends selection; mouse-up without movement clears selection; double click (<0.3 s) selects word, or whole line when in the line-number margin. Clicking an unfocused widget focuses it.
- Wheel: clear selection; if cursor not on last/first visible line, jump cursor there (col 0); else move by `count = int(1 + 0.0025/Δt)` (acceleration; half of Python's `int(1 + (1/Δt)/200)`).

### Margins / display
- Line numbers: width `max(3, digits(line_count)+2)`, `' %i '` right-justified, style `line-number` (bg #444); current line `current-line-number` (#444 on #888); wrapped continuation rows `↳ ` bold.
- Git prefix (2 cols): added `█` #0b0, modified `█` #ea0, deleted `▂` #c00 (on wrapped continuation rows or line 0 deleted drawn as `█`); no mark `'  '`.
- Scrollbar (1 col, no arrows): bg #444, thumb #888; visible = unique displayed lines; top = `min(int(h*vscroll/content), h-1)`; bottom = h if last line visible else `int(h*(vscroll+visible)/content)`, clamped to [top+1, h]; empty content renders nothing.
- Git minimap (1 col right of scrollbar): if content fits, row i active (bg #2ae) when line i has a mark; else marked line i lights row `int(i/content*h)`; inactive bg #444.
- Git blame margin (left of line numbers): width `min(cols//2, max entry length)` when active else 0; entry `<7-char hash> <YYYY-MM-DD UTC author-time> <author>: <summary>`; hash 0000000 → `not committed yet` (reverse video); unsaved buffer → reverse `Save to refresh git blame info...`; wrapped rows ` ↳` bold; bg `#<first 6 hex of hash>`, fg black if `0.299r+0.587g+0.114b > 125` else white.
- Processors/overlays: word under cursor (`\w+` tokens equal to word, #6f6); find matches (#222 on #ff2, current match #222 on #f92, per line); leading/trailing/multiple (≥2 inner) spaces as `·` (or `.` if not encodable), #777; tabs as `─`×(n−1) + `►` with tabstop 4, #777; matching bracket for `[](){}<>` (char under cursor first, else before cursor; within ±5000 chars; #fd0 on #333 bold); TODO (case-insensitive) inside comment tokens (#444 on #EE0); selected line breaks shown as a selected cell.

### Toolbars, menus, dialogs
- Find bar (Frame, #ccc on #444): `Find:    ` field (#000 on #aaa; no-match #000 on #faa), [Up (F2)], [Down (F3)], [Match Case] checkbox, [Close (Esc)]. Editing the field / toggling checkbox: if matches or empty → normal style + move to next match (incl. current), else no-match style. Editor text changes re-evaluate without moving. Ctrl+F: hide replace, show find, exit selection, move to next match (incl. current), focus field, select all its text. Close: find from cursor incl. current; if found select match (anchor at end, cursor at start); focus editor; hide bars.
- Replace bar: `Replace: ` field, [Replace (F4)], [Replace All (F5)]. Ctrl+R = Ctrl+F + show replace + focus & select replace field. Enter in replace field = replace.
- Find: literal substring, case-insensitive unless Match Case; wraps around; returns false if nothing found (cursor restored).
- Replace current: select match, replace, move to next match. Replace All: literal, whole buffer. Easter egg: find == replace, matches exist, Match Case on → "!!! Error: Mind = Blown !!!" animation (0.2 s frames).
- Tab order: find only: field → Up → Down → MatchCase → Close → field; with replace: find field → replace field → Up → Down → MatchCase → Close → Replace → ReplaceAll → find field; Shift+Tab reverse.
- Menu bar (always visible; F7 toggles focus between it and the editor): File (Save Ctrl+S, Restore from git Ctrl+G, Exit Esc); Edit (Undo, Redo, Cut, Copy, Paste, Select All, Find, Replace, Comment/Uncomment Ctrl+K, Select current word Ctrl+W, Jump to new line Ctrl+N, Toggle case Ctrl+T, Move selection up/down Ctrl+Up/Down; disabled `-` separators); View (`[ ] git blame (Ctrl+B)`, shows `[*]` when active); Help (Readme F12, Changelog, License, Third-party-licenses, About). Styles: menu-bar #ccc on #333, selected item #fff on #666, menu #fff on #666.
- Dialogs: Esc closes; focus restored on close. Unsaved changes; external change ("File content of '<name>' has changed": [Ignore] re-reads and updates saved text / [Reload from disk] replaces text keeping row/col); Restore from git ([Cancel]/[Perform git checkout] → `git checkout -- <rel>` in git dir, error dialog "Error performing git checkout" on failure; untracked → "Error restoring file from git": "This file does not seem to be tracked by git."); git blame error on untracked file ("Error getting git blame info"); About (80-wide ASCII monkey animation blinking/winking every 0.5 s, version info, "Made with ♥ by Leistungsabfall."); scrollable read-only dialogs: Readme (with help-page header text, Markdown), Changelog (Markdown), License, third-party-licenses (plain) — Enter/Space/Esc/Backspace close, PgUp/PgDn scroll. Dialog styles: body #fff on #777, text-area bg #333, frame label #fff bold, focused button/checkbox #fff on #333, shadow bg #444.

### Completion
- Prefix = last `\w+` before cursor ('' allowed). Words = whole buffer split on `\W+`, deduplicated, filtered: len > 1, ≠ word under cursor, ≠ prefix, first char alphabetic or starts with `_` and contains a letter. Ranking: (1) case-sensitive `startswith(prefix)`, (2) case-insensitive prefix, (3) fuzzy (prefix chars in order as case-insensitive subsequence); each group sorted case-insensitively; empty prefix → all words in group 2. Completion replaces the prefix. Updates while typing `\w` chars; non-word char ends completion; Enter/Esc close.

### Clipboard
- Linux Wayland (`XDG_SESSION_TYPE=wayland`): `wl-copy` and `wl-copy --primary` (stdin UTF-8), `wl-paste --no-newline`; X11/xorg: `xclip -selection clipboard` (in) / `-o` (out); macOS: `pbcopy`/`pbpaste`; else / on error: file `$TMPDIR/affe_clipboard_<$USER>`, base64 UTF-8, chmod 0600, missing → ''. Read results: `\r\n` → `\n`.
- Startup check (Linux, unless `--headless`/`AFFE_HEADLESS`): session unset/tty → no check; wayland requires wl-copy & wl-paste; x11/xorg requires xclip; missing → hint + exit 1.

### Background tasks (Python: ~1 s loop)
- External changes: skipped while saving or when editor not focused; stat (mtime_ns, ctime_ns, size, ino), re-read only on stat change or every 10 s; decode error → skip; if disk text ≠ saved text → saved text = disk; if editor text also differs → dialog.
- Git info: repo root = walk up from realpath looking for `.git` entry (dir or file → worktrees/submodules via `gitdir:`/commondir); relative path. Fingerprint (no subprocess): HEAD content + ref target, last 20 bytes of index, stat of file, index, logs/HEAD, packed-refs, config, info/exclude, .mailmap and every .gitignore from file dir up to git dir. On fingerprint change or every 10 s: `git --no-optional-locks --literal-pathspecs status --porcelain -- <rel>` (dirty), `git rev-parse --abbrev-ref HEAD` (`HEAD` → `detached*`), untracked check, `git cat-file -p :<rel>` (index version). On text change: diff index version vs current (unsaved) text with unified=0 semantics; per hunk starting at `max(0, c-1)`: `-` line with no later `+` in hunk → deleted mark at start+counter; `+` line → modified if any `-` precedes in hunk else added, counter++.
- Git blame: `git blame --line-porcelain -- <rel>`; refresh when (blame active, fingerprint) changes; failure → retry next tick.
- Subprocesses without shell; stderr discarded; missing executable → exit code 127.

### Saving
- No-op when read-only. Strip trailing whitespace on every line that is not "already in git unchanged" (tracked file and no git mark on that line; untracked → strip all); ensure final `\n` unless last line unchanged in git; restore cursor by (row, col); write in place (truncate+write, keeps inode/permissions), UTF-8, LF; update saved text.

### Highlighting (Python)
- Only custom lexer `src/lexers/text_with_comment_lexer.py` (MULTILINE): `^(#.*)` → comment; `([^\n]*?[ \t])(#.*)` → text + comment; `\n` whitespace; rest text. `text#foo` / `text# foo` are not comments; indented `    # x` is a comment; no string awareness.
- `src/util/lexer_helper.py`: requirements rule (case-sensitive), yocto rule (case-sensitive, INI if any line stripped is `[...]`, else Bash; blacklist `resolv.conf`, `cntlm.conf`, `.tmux.conf`), ordered case-insensitive suffix table, then pygments filename lookup, then `guess_lexer`.
- TODO processor depends on comment tokens → port needs comment info from scope stack.
- `--print`: highlight whole file to stdout.

### Vendored prompt_toolkit patches worth preserving as behaviour
- No default emacs/vi bindings; extra keys Ctrl/Shift + Home/End/PgUp/PgDn; Alt+Home/End ignored.
- Mouse selection/drag/double-click; mouse handler covering margins; wheel acceleration.
- Grapheme-aware cursor (ZWJ emoji, flags, CRLF as one unit) with wcwidth widths; renderer normalizes the cursor when the terminal draws emoji narrower than expected.
- Italic disabled for `TERM=screen*`.
- Scrollbar geometry; NumberedMargin rendering; tab glyphs; visible selected newlines.

### Library research
- two-face provides `two_face::syntax::extra_newlines()` (SyntaxSet) and `two_face::theme::extra()` (LazyThemeSet, `EmbeddedThemeName::MonokaiExtended`). Includes e.g. Bash, C/C++, CMake, Crontab, DotENV, Dockerfile, Git (commit, config, ignore, rebase, attributes), Groovy, INI, Makefile, Markdown, Ninja, Nginx, Objective-C, Perl, Python, Requirements.txt, Robot Framework, Rust, TOML, YAML, …
- two-face does NOT include several bat syntaxes needed for decision 5: SSH Config, sshd_config, fstab, hosts, passwd, group, resolv, syslog, Log, systemd → vendor these `.sublime-syntax` files from the bat repository (pinned commit, keep licence notes) and add them at build time.
- syntect `ParseState` (and `HighlightState`) are `Clone` + comparable → checkpoint caching and early-stop on equal state after an edit. `parse_line` requires one contiguous line → long lines should be skipped.
- `crossterm::event::EnableMouseCapture` also enables 1003 (any-motion) → floods events; igel must enable only `?1002h` + `?1006h` itself.
- Licence: sunfish (chess engine) is believed to be GPL-3.0 while affe is MIT. Decision: ignore the licence issue for now and include the engine in the app; this is an accepted open risk and not a release gate.
- Paint files (`.paint`) are bz2-compressed Python pickles of `Cell(color, char)` objects; reading them from Rust is only possible best-effort via `serde-pickle`. Palette: BLACK #333, GRAY #888, WHITE #fff, BROWN #840, RED #c00, ORANGE #f80, YELLOW #fc0, GREEN #0c0, LIGHT_BLUE #08c, BLUE #00c, PINK #c0c, PURPLE #808. Modes: Draw Block, Fill Area, Draw Line, Draw Arrow, Draw Rectangle, Text. Glyphs: `█ │ ─ ◂ ▸ ▴ ▾ ┼`; printable chars = ASCII printable + `öäüß` + `│├─└ `. Styles: background bg #444, item bg #666 bold, border #666, no-border #444, statusbar bg #333.

## Proposed Solution

### Workspace layout
```
Cargo.toml                 (workspace; exact version pins; Cargo.lock committed)
rust-toolchain.toml        (pinned stable)
crates/igel/              TUI library
  src/terminal.rs  event.rs  key.rs  style.rs  text.rs  buffer.rs (cell grid)
      render.rs (diff)  layout.rs  widget.rs (tree, focus, hit-testing)
      textbuf.rs (rope editing core)  widgets/*  testing.rs (TestBackend)
crates/affe/
  build.rs                 two-face SyntaxSet + vendored syntaxes -> embedded syntect dump
  syntaxes/                TextWithComment + vendored bat syntaxes (with licence notes)
  src/ cli  file  editor/(view, commands, overlays)  highlight/(map, worker, theme)
       git/  clipboard/  background/  ui/(statusbars, find, menus, dialogs)
       eggs/(chess, sunfish, paint, anim)
```

### igel design rationale
Architecture choice is not the bottleneck in Rust (a full 200×60 redraw costs microseconds). What matters: (1) no idle work, (2) minimal terminal output, (3) touching only visible lines, (4) coalescing bursts (paste, wheel). Therefore:
- Retained widgets: widget state, focus and event routing live in igel (like prompt_toolkit containers).
- Immediate drawing: a frame is drawn into a back buffer only when invalidated.
- Renderer diffs against the previous buffer and writes only changed cells in a single `write`, wrapped in synchronized output (DEC mode 2026).
- The event loop drains all pending events before rendering once.
- Cursor is re-synced after wide graphemes (handles terminals drawing emoji narrower than expected).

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
`ropey` clones are O(1) and structurally shared, so workers receive cheap immutable snapshots. The UI thread never blocks on highlighting, git or the file system.

### Incremental highlighting
- The syntax set dump is deserialized on the highlighter thread in parallel with the first (unhighlighted) frame; highlighting appears milliseconds later.
- Checkpoints `(ParseState, HighlightState)` roughly every 32 lines; highlighted line spans in an LRU cache around the viewport; styles interned as `u16`; every span carries an `is_comment` flag (scope stack contains `comment`) for TODO highlighting.
- On edit: shift checkpoints after the edit by the line delta, re-parse from the last checkpoint before the edit, stop as soon as the new state equals the existing checkpoint.
- Priority: visible lines first, then extend coverage to EOF in small preemptible chunks.
- Jump into an unparsed region (e.g. Ctrl+End on a fresh 100k-line file): approximate highlighting by parsing from a fresh state 200 lines above the viewport; replaced by exact result when the full pass catches up.
- Lines > 16 KiB are rendered unhighlighted.
- Syntax re-detection: on load, on save, on path change, and when the first line changes. The yocto INI content check (whole-text scan) runs only on load/save.

### Syntax mapping (ordered; case-insensitive suffix match unless noted)
1. `requirements*.txt` (case-sensitive: contains `requirements` and ends with `.txt`) → Requirements.txt
2. Yocto endings (case-sensitive) `.conf .conf.sample .bb .bbappend .bbclass .inc`, excluding `resolv.conf`, `cntlm.conf`, `.tmux.conf` → INI if any line (trimmed) is `[...]`, else Bash
3. Table (first match wins):

| Suffixes | Syntax |
|---|---|
| `group`, `passwd` | group / passwd (vendored from bat) |
| `shadow` | TextWithComment |
| `hosts` | hosts (vendored) |
| `bashrc`, `profile`, `interfaces`, `.uuu`, `.ac`, `.m4` | Bash |
| `.env` | DotENV |
| `.c`, `.h`, `.c.in`, `.h.in` | C |
| `gitconfig` | Git Config |
| `Cargo.lock` | TOML |
| `.npmrc` | INI |
| `ssh_config`, `/.ssh/config` (and `.ssh/config`) | SSH Config (vendored) |
| `sshd_config` | sshd_config (vendored) |
| `gitignore` | Git Ignore |
| `gitattributes` | Git Attributes |
| `commit_editmsg`, `merge_msg` | Git Commit |
| `git-rebase-todo` | Git Rebase Todo |
| `fstab` | fstab (vendored) |
| `resolv.conf` | resolv (vendored) |
| `config`, `.netrc`, `_netrc`, `.tmux`, `.conf` | TextWithComment |
| `readme`, `readme.md` | Markdown |
| `jenkinsfile` | Groovy |
| `Makefile`, `Makefile.in`, `Makefile.am` | Makefile |
| `build.ninja` | Ninja |
| `cmakelists.txt`, `.cmake` | CMake |
| `syslog` | syslog (vendored) |
| `.log` | Log (vendored) |
| `.txt`, `.text`, `license`, `changelog`, `changes`, `authors` | Plain Text |
| `.pl`, `.perl` | Perl |
| `clang-format`, `kustomization.yaml`, `kustomization.yml`, `kustomization` | YAML |
| `.pu`, `.puml`, `.plantuml` | Objective-C (kept hack; no PlantUML syntax available) |
| `.spec` | Python |
| `.resource` | Robot Framework |

4. syntect lookup by file name / extension (includes vendored systemd for `.service`, `.target`, …)
5. syntect first-line detection (shebang, `<?xml`, modelines)
6. Plain Text

TextWithComment `.sublime-syntax` (hidden; scope `text.plain.comments`): `^#.*$` → `comment.line.number-sign`; `(?<=[ \t])#.*$` → `comment.line.number-sign`.

### Other design points
- Completion: word index (word → count) updated incrementally per edited line from the TextBuffer edit log; never rescans the whole buffer per keystroke.
- Find: match count cached per (revision, query, match-case), computed with `memchr::memmem` (lower-cased copy cached for case-insensitive).
- Git: `cat-file -p :<rel>` + `similar` line diff → existing hunk rules; stat fingerprint + 10 s full refresh ported 1:1.
- Idle: UI thread blocks on the channel; background tick only `stat()`s; git commands only on fingerprint change / 10 s refresh.
- Crates (exact pins): `crossterm`, `ropey`, `unicode-segmentation`, `unicode-width`, `memchr`, `syntect` (onig, parsing, dump-load; dump-create in build-deps), `two-face` (runtime + build-dep), `similar`, `lexopt`, `libc`, `bzip2`, `serde-pickle` (legacy paint import); dev: `tempfile`, `proptest`, `insta`, `criterion`.

## Task Breakdown

**Task 1: Workspace skeleton, CLI, CI**
- Objective: Cargo workspace (`crates/igel` lib, `crates/affe` bin), pinned toolchain, CI workflow `tests.yml` (fmt, clippy `-D warnings`, test on Ubuntu + macOS).
- Guidance: port argument parsing with `lexopt` (optional path, `--headless`, `--print`, `--update`, `-v/--version`); version from `AFFE_VERSION` (release), else `git describe --tags`, else `dev` (set by `build.rs`). Python code and its CI remain untouched.
- Tests: CLI parsing unit tests.
- Demo: `cargo run -p affe -- -v` prints `dev`; `--help` lists flags.

**Task 2: igel text width & styles**
- Objective: grapheme iteration + cell width; style system.
- Guidance: `unicode-segmentation` + `unicode-width` with emoji presentation rules (ZWJ sequences / flags = 2 cells, text-presentation emoji = 1), ASCII fast path. `Style` (fg/bg/bold/italic/reverse/underline, merge), parser for strings like `"#ccc bg:#333 bold noitalic"`, stylesheet with hierarchical class lookup (`search.current` falls back to `search`), RGB → 256-colour quantization, colour depth detection via `COLORTERM`.
- Tests: width cases from `test/test_emoji_width.py`; style parse/merge/quantization.
- Demo: example binary printing grapheme widths for sample strings.

**Task 3: igel cell buffer, diff renderer, terminal**
- Objective: efficient full-screen frames.
- Guidance: cell grid (one grapheme + width + style + wide-continuation marker); diff writes only changed cells with minimal cursor/SGR escapes in a single write wrapped in DEC 2026; cursor re-sync after wide graphemes. Terminal: raw mode, alternate screen, mouse `?1002h` + `?1006h` only, bracketed paste, title set/reset, panic hook restoring the terminal, italic disabled on `TERM=screen*`. `TestBackend` with a virtual screen.
- Tests: only changed cells emitted; wide-char overwrite; style continuity; identical frame → zero bytes.
- Demo: `hello` example: styled box, correct redraw on resize, `q` exits.

**Task 4: igel event loop, keys, mouse**
- Objective: input routing with coalescing.
- Guidance: input thread → channel; cloneable `AppHandle` (user events + invalidate from other threads); loop drains pending events, merges consecutive wheel events, renders once if invalidated. `Key` normalization of crossterm events incl. Ctrl+Space, Ctrl+/ variants (`\x1f`, Ctrl+7, Ctrl+_), Ctrl/Shift + Home/End/PgUp/PgDn, F1–F12, Alt+Home/End ignored. Mouse down/up/drag/wheel with timestamps; double-click detector (0.3 s).
- Tests: key normalization, double-click detector, coalescing with a fake event source.
- Demo: `keylog` example shows events live; idle CPU ≈ 0 %.

**Task 5: igel `TextBuffer` (editing core)**
- Objective: rope-based editable buffer shared by the editor and single-line inputs.
- Guidance: `ropey`; char index ↔ (line, col); grapheme-aware movement; preferred column; selection anchor; revision counter; edit log (range + line delta) for workers; read-only flag. Undo/redo storing operations + cursor/selection before/after; consecutive typed chars grouped until cursor jump or another command; navigation never clears redo; any edit does.
- Tests: emoji cursor cases from Python (e.g. Right at end of flag lines), undo grouping, redo surviving navigation.
- Demo: test suite + small REPL example.

**Task 6: igel layout, widget tree, focus, hit-testing**
- Objective: UI composition primitives.
- Guidance: `Rect`; HSplit/VSplit with fixed/fill/conditional children; float layer (dialogs, cursor-anchored popups); `Widget` trait (render, handle_event → `EventResult`, focusable, cursor position); focus manager with Tab/Shift+Tab order per container and a focus stack (modal floats restore previous focus); mouse routing by rects recorded during render.
- Tests: TestBackend tests for layout sizes, focus cycling, modal capture, hit-testing.
- Demo: example with two panes and a toggleable float.

**Task 7: igel widgets**
- Objective: Label, Button, Checkbox, LineInput, Frame, Dialog, MenuBar, ListPopup, ScrollView.
- Guidance: LineInput built on `TextBuffer` (selection, Ctrl+A, undo, clipboard via trait); Dialog (title, body, buttons, Esc close callback, Left/Right/Tab between buttons); MenuBar (menus, separators, disabled items, mutable item text, keyboard + mouse); ListPopup (max height 16, scroll offset 1); ScrollView (read-only text with scrollbar, PgUp/PgDn).
- Tests: `insta` snapshot + interaction tests per widget.
- Demo: `gallery` example showing all widgets.

**Task 8: affe minimal end-to-end editor**
- Objective: open, edit, save, quit.
- Guidance: port `check_for_file` (all cases listed in Background); UTF-8 → latin1 fallback, CRLF/CR → LF. `EditorView` renders only visible lines with soft wrap, keeps cursor visible; basic typing, arrows, Backspace, Enter, Home/End, PgUp/PgDn. Ctrl+S save (UTF-8, LF, in-place, strip trailing whitespace, ensure final newline — git-aware rules in Task 21). Esc with unsaved changes → Dialog ([Go back] [Save & Exit] [Exit without saving]). Top/bottom status bars (path, `*`, `[READ-ONLY]`, row:col, emoji); terminal title.
- Tests: file-check logic, save semantics, view snapshots.
- Demo: `cargo run -p affe -- notes.txt` → edit, save, exit.

**Task 9: Line numbers & scrollbar margins**
- Objective: line-number margin and scrollbar margin.
- Guidance: width `max(3, digits+2)`, current-line style, `↳` on wrapped rows; scrollbar geometry as described in Background.
- Tests: cases from `test/test_scrollbar_margin.py`; line-number snapshots.
- Demo: scrolling a long file shows correct numbers and thumb.

**Task 10: Navigation & selection commands**
- Objective: all cursor/selection behaviour.
- Guidance: arrows collapse selection to start/end; Shift+arrows extend (clear when back at anchor); Shift+Home/End re-anchoring; Ctrl+Left/Right word-class jumps; Ctrl+Home/End and Ctrl+PgUp/PgDn; PgUp/PgDn and Shift+PgUp/PgDn (half page); Ctrl+A; Ctrl+W.
- Tests: ported handler/text_helper tests for these commands.
- Demo: keyboard navigation and selection identical to current affe.

**Task 11: Editing commands**
- Objective: port the editing logic of `src/handlers/keys.py` and `src/util/text_helper.py`.
- Guidance: auto-pairing/type-over, smart Enter, Ctrl+N, Tab/Shift+Tab indent/unindent/snap-to-4, smart Backspace, Delete, Ctrl+Up/Down move lines, Ctrl+T toggle case, Ctrl+K (+ Ctrl+/) comment toggle with fixed prefix table; all quirk fixes from Requirement 10.
- Tests: ported handler tests + one regression test per quirk fix.
- Demo: all README shortcuts except clipboard, find and git.

**Task 12: Clipboard**
- Objective: system clipboard integration.
- Guidance: backends wl-copy/wl-paste (+ primary), xclip, pbcopy/pbpaste, file fallback (base64, 0600); startup clipboard-tool check honouring `--headless` / `AFFE_HEADLESS`; Ctrl+C/Ctrl+X whole-line semantics; Ctrl+V; bracketed paste normalization.
- Tests: file backend round-trip; cut/copy/paste semantics.
- Demo: copy/paste between affe and other applications.

**Task 13: Mouse**
- Objective: full mouse support in the editor.
- Guidance: click places cursor (incl. margins/scrollbar area), drag selects, mouse-up without movement clears selection, double-click selects word / whole line in line-number margin, wheel jump-to-edge then accelerated scroll (`int(1 + 0.0025/Δt)`, half of Python's acceleration), clears selection; focus on click.
- Tests: synthetic mouse event tests.
- Demo: mouse selection, scrolling, double-click.

**Task 14: Syntax assets, mapping, `--print`**
- Objective: syntax selection and one-shot whole-file highlighting for `--print`.
- Guidance: `build.rs`: two-face `extra_newlines()` → `into_builder()` → add `syntaxes/` (TextWithComment + vendored bat syntaxes from a pinned commit with licences: SSH Config, sshd_config, fstab, hosts, passwd, group, resolv, syslog, Log, systemd) → uncompressed dump embedded via `include_bytes!`. Theme: `two_face::theme` MonokaiExtended. Mapping module implementing the table above. `--print` prints the highlighted file (exit 1 if file missing).
- Tests: port of `test/test_lexer_helper.py` adjusted to bat's syntaxes; TextWithComment scope tests using the `test/test_lexers.py` input; first-line detection (shebangs).
- Demo: `affe --print some.py`, `affe --print ~/.ssh/config`.

**Task 15: Incremental background highlighter**
- Objective: live highlighting in the editor within the 5 ms keystroke budget.
- Guidance: highlighter worker per the design (checkpoints, viewport priority, equal-state early stop, approximate sync for jumps, long-line cutoff, `is_comment` flag, re-detection rules, parallel syntax-set loading); editor merges viewport spans and invalidates when results arrive.
- Tests: `proptest` equivalence (incremental == full re-highlight after random edits); re-detection tests replacing `test/test_update_lexer.py`; criterion benches for edits at start/end of a 100k-line file.
- Demo: open a big file, Ctrl+End, type quickly — no input lag.

**Task 16: Display overlays**
- Objective: port the processors.
- Guidance: word under cursor; leading/trailing/multiple whitespace `·` (fallback `.` for non-UTF-8 locale); tabs `─…►` (tabstop 4); matching bracket (±5000 chars, char under cursor first, then before cursor); TODO inside comment spans; selected newline cell. All computed per visible line only.
- Tests: per-line overlay computation unit tests.
- Demo: visual parity with `res/screenshot.png`.

**Task 17: Find & Replace**
- Objective: both toolbars with full behaviour.
- Guidance: Ctrl+F/Ctrl+R; Up (F2), Down (F3), Match Case, Close; Replace (F4), Replace All (F5); Enter; Tab order; no-match style; match highlighting with current match; `(match k of n)` via the revision cache; close selects current match; Esc priority; literal Replace All.
- Tests: ported find/replace tests.
- Demo: find/replace in a large file.

**Task 18: Fuzzy completion**
- Objective: Ctrl+Space completion.
- Guidance: incremental word index; existing ranking/filters; ListPopup at the cursor; updates while typing; Tab/Down/Ctrl+Space next, Shift+Tab/Up previous, Enter/Esc close.
- Tests: ported ranking tests; index correctness under edits; bench: suggestions < 5 ms on a 100k-line file.
- Demo: completion in a large source file.

**Task 19: Main menu & help dialogs**
- Objective: always-visible MenuBar (File/Edit/View/Help; F7 toggles focus between it and the editor) with all actions wired.
- Guidance: Readme (F12, with help header), Changelog, License, third-party licences (+ two-face acknowledgements) in ScrollView dialogs; texts embedded via `include_str!`; About dialog with monkey animation driven by an `AppHandle` timer.
- Tests: menu navigation snapshots; action dispatch.
- Demo: everything reachable through the menu bar (F7 focuses it).

**Task 20: Background worker & external changes**
- Objective: 1 s tick with change-driven work.
- Guidance: stat-based file check, re-read on stat change or every 10 s, skip while saving or a dialog is open, [Ignore]/[Reload from disk] dialog; send UI events only on actual state change.
- Tests: port of `test/test_check_for_external_changes.py`.
- Demo: modify the file in another terminal → dialog appears.

**Task 21: Git diff marks, minimap, branch**
- Objective: inline git integration.
- Guidance: repo discovery (incl. `.git` files/worktrees), fingerprint cache port, branch (`detached*`), dirty, untracked, index content, `similar` diff + hunk rules, 2-col prefix (`█`/`▂` + continuation rules), minimap margin, branch + dirty `*` in top status bar, git-aware save stripping.
- Tests: port of `test/test_git_helper.py` (real repos in temp dirs) + diff-mark cases.
- Demo: edit a tracked file and watch marks and minimap.

**Task 22: Git blame & restore**
- Objective: Ctrl+B blame and Ctrl+G restore.
- Guidance: `--line-porcelain` parsing; margin with hash-derived background + luminance contrast; uncommitted lines reversed; "Save to refresh…" while unsaved; `[*]`/`[ ]` menu item; Esc priority; Ctrl+G confirm dialog, `git checkout --`, error dialogs.
- Tests: ported blame parse/refresh tests.
- Demo: toggle blame; restore a file.

**Task 23: Easter eggs I – Mind = Blown & chess**
- Objective: replace-easter-egg animation and chess.
- Guidance: Mind = Blown animated dialog (find == replace, Match Case on, matches exist). Port sunfish to Rust (engine module + worker thread). Chess UI for paths ending in `chess.py`: 7-wide squares with existing colours, click-click and drag moves, opponent last-move highlight, easy mode with hints, win/loss detection, exit.
- Tests: 20 legal moves from the start position, engine finds mate-in-1, no illegal king moves.
- Demo: `affe chess.py`.

**Task 24: Easter eggs II – paint**
- Objective: paint app for `.paint` / `.paint.txt`.
- Guidance: palette and modes (2-wide block brush with Bresenham, flood fill, line, arrow, rectangle, text), keyboard cursor, paste, undo, toolbar. New versioned bz2 file format; best-effort legacy pickle import via `serde-pickle` during startup validation, before the TUI starts. If a legacy file cannot be imported: print an error message naming the file to stderr, do not open the TUI, exit with status 1.
- Tests: Bresenham, flood fill, save/load round-trip.
- Demo: `affe art.paint`.

**Task 25: Performance gates**
- Objective: enforce the performance targets.
- Guidance: consolidate criterion benches (frame render, keystroke at EOF on 100k lines, completion, find count); hidden `--exit-after-first-frame` flag for a startup timing test (generous CI threshold); idle-CPU measurement script; document results.
- Tests: benches/timing checks in CI.
- Demo: benchmark report showing all targets met.

**Task 26: Distribution & cutover**
- Objective: ship the Rust version and remove Python.
- Guidance: `--update` via `curl` + semver comparison; rewrite `install` (OS/arch detection, download `affe-<target>.tar.gz`, keep backup/rollback and PATH setup); `release.yml` building x86_64/aarch64 linux-musl and x86_64/aarch64 apple-darwin; `unit_tests.yml` → cargo; delete `src/`, `lib/`, `test/`, `requirements.txt`, Python `scripts/` (`affe` launcher, `install.sh`, `test.sh`) and remaining Python tooling; update README (prerequisites, highlighting FAQ, known limitations) and CHANGELOG; regenerate `third-party-licenses.txt`; the sunfish licence question is not a release gate (engine ships as decided).
- Tests: CI green; release dry run produces artifacts.
- Demo: install from a local release artifact and run `affe`.
