# Changelog

## 2.0.1 - unreleased

* Restore some original behavior

## 2.0.0 - 2026-12-25

`affe` is now written in Rust. The Python implementation is gone.

* Update from any older release with `affe --update` (or run `curl -fsSL https://affe.sh/install | sh`).
  The old Python installation in `~/.affe` is replaced.
* Huge performance improvements
* Syntax highlighting: replaced `pygments` with `bat`
* Scrollbars can be dragged with the mouse, in the editor, the help dialogs and the completion popup (clicking the track jumps there)
* Fix scrollbar behavior on files containing wrapped lines
* Toggling comments in `.php` files no longer appends a stray `*/`
* `Ctrl+/` is detected by proper key events (no more accidental comment toggling by other key sequences)
* `Ctrl+C` on the last line of a file without a trailing newline no longer changes the text
* Replace All inserts the replacement literally (backslashes are not interpreted)
* Toggling comments checks each selected line after its own indentation; blank lines are ignored
* Toggling comments in Markdown files uses `<!-- -->`
* New comment prefixes for more file types (e.g. `//` for `.scss`, `.less`, `.sass` and `.sql` uses `--`)
* Chess: stricter move legality
* `Esc` closes dialogs, menus, completion and toolbars step by step before it exits

## 1.1.6 - 2026-10-22

* Performance improvements

## 1.1.5 - 2026-09-02

* Restore original terminal title on exit
* Update dependencies

## 1.1.4 - 2026-08-10

* Improve emoji support
* Update terminal title with current file name
* Update dependencies

## 1.1.3 - 2026-07-12

* Improve startup time by lazy-loading some imports
* Add lexer support for the following files:
  * `.npmrc`
  * `Kustomization`

## 1.1.2 - 2026-06-15

* Add `-v, --version` flag to display the current version of `affe` and exit.
* Fix Wayland clipboard paste appending a spurious trailing newline.

## 1.1.1 - 2026-04-28

* Fix `TextWithCommentLexer` to correctly handle inline comments by ensuring a space before the `#` is required for it to be recognized as a comment. This prevents valid text containing `#` from being misclassified as a comment.

## 1.1.0 - 2026-04-24

* Re-release after move to GitHub and using GitHub releases for distribution
* **Hint:** The update process has been changed. If you have installed a previous version of `affe` < `1.1.0`, please delete it from `/usr/local/bin/affe` before installing the new version.
