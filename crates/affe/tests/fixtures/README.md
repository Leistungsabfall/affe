# Test fixtures

The Python implementation of Affe was removed in the cutover to Rust (Task 26). Its last commit is
`149165e` ("fix scrollbar behavior on files with wrapped lines"). The files here were generated from
that implementation, so the Rust tests compare with it **without Python and without the Python
sources**. Nothing in `cargo test` needs `python3`.

To run the generators, check out the Python tree of that commit, for example
`git worktree add /tmp/affe-python 149165e`, and point the scripts at its `src/` directory
(`AFFE_PYTHON_SRC=/tmp/affe-python/src` for the paint scripts, a path argument for the others).
`generators/` contains the scripts; they import the unmodified Python modules and replace
`prompt_toolkit` with stubs where needed.

## Paint: legacy files

`legacy_*.bz2` are genuine `.paint` files of the **Python** editor (bzip2-compressed pickles of
`list[list[module3.Cell]]`, global `util.super_important_modules.module3.Cell`). They are named
`.bz2` because `*.paint` is git-ignored; the tests copy them to `old.paint` where needed.
`legacy_*.expected` is the board the generator wrote (`W H colors glyphs`: colours are hex digits,
the index in `module3.Color`; `.` is the empty `char`).

| name                  | content                                                                |
|-----------------------|------------------------------------------------------------------------|
| `tiny`                | 6 x 3: black, red `x`, white with a space glyph, blue `┼`              |
| `all_colors`          | 24 x 4: all 12 colours (plain and with `█`), `öäüß│├─└`, nbsp, arrows, a 🐒 |

`*_default` was written by the **real** Ctrl+S handler of `module3.py` (the default pickle
protocol of the generating Python, 3.15 here: protocol 5). `*_p2` ... `*_p5` use the same two
lines as the handler (`bz2.open(...); pickle.dump(board, file, protocol=N)`) with an explicit
protocol, to cover `GLOBAL` (protocol 2 and 3) and `STACK_GLOBAL` with `FRAME` (4 and 5).

Regenerate: `python3 generators/paint_ref.py fixtures <outdir>`.

## Paint: golden answers (`paint_golden_*.txt`)

Answers of the real `module3.py` to the cases of the differential tests in
`src/eggs/paint/tests.rs` (`drawing`, `text_tool`, `text_load`) and
`src/eggs/paint/app_tests.rs` (`sessions`). The cases come from fixed seeds of the tests, so they are
the same on every run. The first line of a golden file is `inputs-fnv1a: <hash>` of the request lines;
the tests fail with a clear message when the generated cases no longer match. The other lines are the
answers, one per case, in the wire format described in `generators/paint_ref.py` and
`generators/paint_session_ref.py`.

Regenerate: write the request lines of a test (`cases` / `lines`) to a file, run
`python3 generators/paint_ref.py serve < cases > answers` (`paint_session_ref.py serve` for
`sessions`) and put the header line in front of `answers`.

## Sunfish: golden search table (`sunfish_golden.txt`)

For the 12 positions of `differential_cases()` in `src/eggs/sunfish/tests.rs`, one line per
iterative-deepening step: `<position> <depth> <move> <score> <nodes>`, produced by the real
`sunfish.py`. `sunfish_golden_input.txt` holds the request lines.

Regenerate: `python3 generators/sunfish_ref.py <sunfish.py> < sunfish_golden_input.txt > sunfish_golden.txt`.

## Mind = Blown frames

`PYTHON_FRAME_FINGERPRINTS` in `src/eggs/mind_blown/tests.rs` holds the byte length and FNV-1a hash of
each of the 16 frames of `module1.py`. Regenerate with `python3 generators/mind_blown_frames.py <module1.py>`.
