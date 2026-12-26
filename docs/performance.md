# Performance

The targets come from Requirement 8. All of them are measured on a generated 100 000-line,
5 to 7 MB Python-like file (`crates/affe/benches/common/mod.rs`, `gate_text`; the same generator
serves the benchmarks and the tests) and a 200x60 terminal.

| Target | Requirement |
|---|---|
| First frame within **50 ms** of the launch | 8.1 |
| A key at the end of the file, and the frame it causes, within **5 ms** | 8.2 |
| About **0% CPU** while idle | 8.3 |
| A `criterion` suite for keystroke-to-render latency on 100 000 lines | 8.4 |
| A startup timing test in CI | 8.5 |

Completion (Ctrl+Space) and the find match count follow the same 5 ms budget as a keystroke,
because each is part of the frame a key causes.

## How to run the gates

| What | Command |
|---|---|
| Consolidated benchmark of every target (criterion, prints a `GATE` verdict per scenario) | `cargo bench -p affe --bench gates` (add `-- --quick` for a fast run) |
| All benchmarks (highlight, find, completion, git, chess, gates) | `cargo bench -p affe` |
| The targets as failing tests, strict | `cargo test --release -p affe --test perf_gates` |
| Startup of the real binary on a pseudo-terminal | `cargo test --release -p affe --test startup -- --nocapture` |
| Idle CPU, as a test | `cargo test --release -p affe --test idle_cpu -- --nocapture` |
| Idle CPU, as a script (Linux and macOS) | `cargo build --release -p affe && scripts/idle_cpu.sh` |

`cargo test --workspace` (debug build) runs the same tests leniently, so that it never flakes:
`perf_gates` multiplies the targets by 50, `startup` allows 500 ms, `idle_cpu` uses a
2 000-line file and allows 10%. The highlighter scenario of `perf_gates` runs in release builds only
(highlighting 100 000 lines takes minutes without optimisation).

Environment variables:

| Variable | Effect |
|---|---|
| `AFFE_PERF_FACTOR` | Multiplies the targets of `perf_gates` (default 1 in release, 50 in debug). CI uses 4. |
| `AFFE_STARTUP_BUDGET_MS` | Startup budget of `tests/startup.rs` (default 50 in release, 500 in debug). CI uses 500. |
| `AFFE_IDLE_THRESHOLD_PCT` | Idle CPU limit of `tests/idle_cpu.rs` (default 1 in release, 10 in debug). |
| `IDLE_LINES`, `IDLE_SETTLE`, `IDLE_WINDOW`, `IDLE_THRESHOLD` | Parameters of `scripts/idle_cpu.sh` (100000, 5 s, 10 s, 1.0%). |

`perf_gates` checks the 95th percentile of 100 samples (15 in debug) per scenario, after two
unmeasured rounds. `startup` checks the median of 5 runs after one unmeasured run.

### What is measured

* **Frame**: the application renders the 200x60 cell buffer and the renderer diffs it into escape
  sequences (a new renderer, so the whole screen is written). No terminal I/O.
* **Keystroke**: one key event handled by `AffeApp` and the frame it causes, as the event loop does
  it (render, diff). The edit is a typed character, alternating with Backspace so that the file
  stays the same. The variants: at the top and at the end of the file, with git diff marks
  (every 100th line), with the find toolbar open (query `return`, 50 000 matches, editor focused),
  a character typed in the find field, and with the highlighter attached (the edit is handed to the
  worker thread, which runs concurrently; its replies are merged outside the measurement).
* **Completion**: Ctrl+Space after a 3-character prefix at the end of the file, with the word index
  already built (the first use builds it, see below), including the popup frame.
* **Find count**: the scan that counts the matches of `return` on the first frame after an edit
  (the folded copy of the text is stale).
* **Startup, in process**: reading the file, building the buffer and the UI, and the first frame.
* **Startup, whole process** (`tests/startup.rs`): the binary is started with the hidden
  `--exit-after-first-frame` flag on a pseudo-terminal of 200x60 (`openpty`); the time runs from the
  spawn to the exit of the process. The first frame is the frame the event loop draws before it
  reads any input: it is written and flushed through the terminal backend, and then the loop
  returns and the terminal is restored as usual (so the output also holds the enter and leave
  sequences). It is the frame before the highlighter's first reply. The flag only applies to the
  editor; the chess and paint modes ignore it. The measurement includes the process start, the
  terminal setup and reading the file, but not the time a real terminal emulator needs to paint.
* **Idle CPU**: the CPU time of the editor process (user + system) over a window with no input,
  after a settle time. Right after the start the highlighter catches up on the whole file, which
  costs about 2 s of CPU, so the window starts after 5 s. `/proc/<pid>/stat` (Linux) or `ps`
  (macOS, resolution 10 ms) provide the time; with a 5 to 10 s window the resolution is 0.2% to 0.1%.

## Results

Machine: Apple M4 Pro, macOS 26.7.4, Rust 1.100.1 (the pinned toolchain), release profile,
20 December 2026. Times are milliseconds. `perf_gates` samples: p95 of 100; criterion: its
estimate (`--quick`).

| Scenario | Target | Median | p95 | Met |
|---|---|---|---|---|
| Full frame (render + diff), top of the file | 5 ms | 0.62 | 0.70 | yes |
| Full frame, end of the file | 5 ms | 0.70 | 0.75 | yes |
| Keystroke to render, end of the file | 5 ms | 0.80 | 0.90 | yes |
| Keystroke to render, top of the file | 5 ms | 0.74 | 0.81 | yes |
| Keystroke at the end, with git marks | 5 ms | 0.83 | 0.89 | yes |
| Keystroke at the end, find toolbar open (50 000 matches) | 5 ms | 1.88 | 1.98 | yes |
| Character typed in the find field | 5 ms | 1.22 | 1.37 | yes |
| Keystroke at the end, highlighter attached | 5 ms | 0.86 | 0.98 | yes |
| Ctrl+Space, 3-character prefix, at the end | 5 ms | 1.34 | 1.42 | yes |
| Suggestions alone, 3-character prefix | 5 ms | 1.02 | 1.13 | yes |
| Find match count after an edit, case-insensitive | 5 ms | 0.98 | 1.15 | yes |
| Find match count after an edit, match case | 5 ms | 0.89 | 0.91 | yes |
| Startup, in process (read, buffer, UI, first frame) | 50 ms | 2.6 | 3.1 | yes |
| **Startup, whole process, to the first frame** (6.7 MB file) | 50 ms | **8.2** | 9.3 | **yes** |
| Idle CPU (100 000 lines, 5 s window after 5 s) | ~0% | 0.000% (below the 0.2% resolution) | | yes |

The idle process has 4 threads (UI, input, highlighter, background worker); in 12 s of idle time (a manual
`ps` run) it used 0.01 s of CPU, which is below 0.1%.

Other measurements from the existing benchmarks on the same machine (100 000 lines):

| Benchmark | Time |
|---|---|
| Highlighter, edit at the end of the file, viewport spans (`highlight_engine/edit_at_end/viewport`) | 0.42 ms |
| Highlighter, edit at line 10 (`edit_at_start/viewport`) | 1.16 ms |
| Highlighter, catch-up of the whole file (runs on the worker thread, once) | 1.84 s |
| Keystroke to render with highlighting, end of the file (`keystroke_to_render/edit_at_end`) | 0.40 ms |
| Git diff of the edited text against the index (on the background worker, never on the UI thread) | 5.8 ms (a few edits), 9.2 ms (10 000 changed lines), 13.3 ms (every line changed) |
| Git marks: keystroke with 1 000 marks | 0.58 ms |

### Verdict

Every target of Requirement 8 is met on this machine, with a wide margin: the first frame is on
the screen after 8 ms (target 50 ms), and the slowest keystroke scenario takes 2 ms (target 5 ms).
No optimisation was needed for the task. Details that are worth knowing:

* The first Ctrl+Space of a session builds the index of all words of the file on the UI thread:
  about 28 ms for 100 000 lines with 50 000 distinct words (`gate_completion/first_use_builds_index`).
  It happens once, and the spec has no budget for it, but it is above the 5 ms of a keystroke. Building
  the index on the background worker would remove that pause.
* The startup number is for a pseudo-terminal read by the test. A real terminal emulator adds the
  time it needs to parse and paint the first frame.
* Debug builds are 8 to 40 times slower than release builds (`cargo test` output shows the numbers);
  the gates only fail there for a complexity regression, not for a slow machine.
* Not measured: Linux (the idle script and the `/proc` code path are written for it and run in
  CI on `ubuntu-latest`, but were only run on macOS here), and a machine that is slower than this one.

## CI

`.github/workflows/tests.yml` runs, after fmt, clippy and `cargo test --workspace`:

* `cargo test --release -p affe --test perf_gates --test startup --test idle_cpu` with
  `AFFE_PERF_FACTOR=4` and `AFFE_STARTUP_BUDGET_MS=500`, so that a shared runner that is four times
  slower than this machine still passes, and a real regression (an O(n) scan per keystroke costs
  tens of milliseconds) still fails;
* `cargo bench -p affe --no-run` (non-blocking), to keep the benchmarks compiling.
