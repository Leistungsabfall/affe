use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use igel::{CrosstermSource, EventLoop, RenderOptions, Terminal};

use affe::app::{AffeApp, AppEvent, AppOptions, window_title};
use affe::background::{self, ExternalChanges, Signature};
use affe::clipboard::check::{self, ClipboardCheck};
use affe::clipboard::{Platform, SharedClipboard, SystemClipboard};
use affe::eggs::chess::{self, ChessApp};
use affe::eggs::engine_thread;
use affe::eggs::paint::{self, PaintApp, PaintDocument};
use affe::file::{self, FileCheck};
use affe::first_frame::ExitAfterFirstFrame;
use affe::git::{GitBlame, GitInfo};
use affe::ui::statusbar::EMOJIS;
use affe::{cli, highlight, prompt, update};

fn main() -> ExitCode {
    let cli = match cli::parse_args(std::env::args_os().skip(1)) {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("affe: {error}");
            eprintln!("Try 'affe --help' for more information.");
            return ExitCode::from(2);
        }
    };

    if cli.help {
        print!("{}", cli::help_text());
        return ExitCode::SUCCESS;
    }

    if cli.version {
        println!("{}", cli::VERSION);
        return ExitCode::SUCCESS;
    }

    if cli.update {
        return ExitCode::from(update::run_system(cli::VERSION));
    }

    // Python order: the clipboard tool check comes before `check_for_file` (and so even before
    // the "I need a file to open" message).
    if let Err(code) = check_clipboard_tools(cli.headless) {
        return code;
    }

    let Some(path) = cli.path.as_deref() else {
        println!(
            "This is affe - a full-fledged editor (version {}).",
            cli::VERSION
        );
        println!("I need a file to open");
        return ExitCode::SUCCESS;
    };

    let read_only = match check_file(path, cli.print) {
        Ok(read_only) => read_only,
        Err(code) => return code,
    };

    if cli.print {
        return print_file(path);
    }

    // The paint easter egg reads its file now, during startup validation: a file that cannot be
    // imported is reported before the terminal is initialised (Requirement 3.5).
    if paint::is_paint_path(path) {
        return start_paint(path);
    }

    // Stat before reading: if the file changes after this point, the background worker sees a
    // different signature and reads it again.
    let signature = Signature::of(path);
    let text = match file::read_file(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("affe: can't read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    // The chess easter egg replaces the editor (the file was still checked and read above, as in
    // Python, but it is neither shown nor saved).
    let result = if chess::is_chess_path(path) {
        run_chess(path)
    } else {
        run_editor(path, text, read_only, signature, cli.exit_after_first_frame)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("affe: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Loads the canvas of a paint file (`.paint`, `.paint.txt`) and starts the paint app.
///
/// If the file cannot be read (a damaged file, or a legacy file of the old Python editor that
/// cannot be imported), this prints an error message that names the file to standard error and
/// returns exit status 1. The terminal has not been touched at that point: no alternate screen,
/// no raw mode.
fn start_paint(path: &Path) -> ExitCode {
    let document = match paint::load_for_startup(path) {
        Ok(document) => document,
        Err(error) => {
            eprintln!("affe: can't open {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    match run_paint(path, document) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("affe: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The startup check for the clipboard tools (Requirement 37.5): on Linux, unless `--headless` or
/// `AFFE_HEADLESS` bypass it, prints the hint and returns exit status 1 if a tool is missing.
fn check_clipboard_tools(headless: bool) -> Result<(), ExitCode> {
    let platform = Platform::current();
    let affe_headless = std::env::var("AFFE_HEADLESS").ok();
    if !check::is_enabled(platform, headless, affe_headless.as_deref()) {
        return Ok(());
    }
    let session = std::env::var("XDG_SESSION_TYPE").ok();
    let path = std::env::var_os("PATH").unwrap_or_default();
    match check::check_for_clipboard_manager(platform, session.as_deref(), |tool| {
        check::which_in(tool, &path)
    }) {
        ClipboardCheck::Ok => Ok(()),
        ClipboardCheck::Missing { package } => {
            print!("{}", check::hint(package));
            let _ = io::stdout().flush();
            Err(ExitCode::FAILURE)
        }
    }
}

/// Runs `check_for_file` and reports problems like the Python editor. Returns whether to open the
/// file read-only, or the exit code if Affe must stop.
fn check_file(path: &Path, ignore_readonly: bool) -> Result<bool, ExitCode> {
    let check = file::check_for_file(path, ignore_readonly);
    if let Some(message) = check.message(path) {
        print!("{message}");
        let _ = io::stdout().flush();
    }
    if let Some(status) = check.exit_status() {
        return Err(ExitCode::from(status));
    }
    if check == FileCheck::ReadOnlyPrompt {
        return match prompt::wait_for_enter_or_ctrl_c() {
            prompt::Answer::Continue => Ok(true),
            prompt::Answer::Quit => Err(ExitCode::SUCCESS),
        };
    }
    Ok(false)
}

/// `--print` (Requirement 42.5, 42.6): writes the highlighted file to stdout. A missing file
/// gives the Python message and exit status 1 (`check_for_file` accepts missing files, because
/// the editor can create them).
fn print_file(path: &Path) -> ExitCode {
    if !path.exists() {
        println!("File does not exist.");
        return ExitCode::FAILURE;
    }
    let text = match file::read_file(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("affe: can't read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let set = highlight::assets::syntaxes();
    let syntax = highlight::mapping::select_syntax_for_text(set, &path.to_string_lossy(), &text);
    let mut out = io::BufWriter::new(io::stdout().lock());
    let result = highlight::print::write_highlighted(
        &mut out,
        &text,
        set,
        syntax,
        highlight::assets::theme(),
        RenderOptions::detect(),
    )
    .and_then(|()| out.flush());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // `affe --print file | head` closes the pipe early: not an error worth reporting.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("affe: {error}");
            ExitCode::FAILURE
        }
    }
}

/// A status emoji chosen at random (std's randomly seeded hasher is random enough here).
fn random_emoji() -> &'static str {
    let n = RandomState::new().hash_one(std::time::SystemTime::now());
    EMOJIS[(n % EMOJIS.len() as u64) as usize]
}

/// Opens the full-screen editor and runs it until the user exits (or, with the hidden
/// `--exit-after-first-frame`, until the first frame is on the screen; the chess and paint
/// modes ignore that flag).
///
/// The terminal is left (raw mode, alternate screen, mouse and paste modes, and the window title,
/// which igel resets to empty like the Python `reset_terminal_title`) on every way out of this
/// function, including a panic (igel's panic hook). The input thread is detached and stays
/// blocked in a read; returning from `main` ends the process without waiting for it. The same
/// goes for the background worker, which is woken and told to stop (it never delays the exit).
fn run_editor(
    path: &Path,
    text: String,
    read_only: bool,
    signature: Option<Signature>,
    exit_after_first_frame: bool,
) -> io::Result<()> {
    let mut app = AffeApp::new(AppOptions {
        path: path.to_path_buf(),
        text,
        read_only,
        emoji: random_emoji(),
        clipboard: SharedClipboard::new(SystemClipboard::detect()),
    });
    // A middle dot for visible spaces if the locale is UTF-8, a period otherwise.
    app.set_unicode_glyphs(affe::editor::overlays::locale_is_utf8(|name| {
        std::env::var(name).ok()
    }));
    let mut terminal = Terminal::new()?;
    terminal.set_title(&window_title(path))?;
    let mut event_loop = EventLoop::new(terminal)?;
    // The highlighter thread loads the syntax set while the first frame is drawn and posts its
    // results to the loop, which redraws. It is detached: it ends when the app (and with it the
    // client) is dropped, and in any case with the process.
    let handle = event_loop.handle();
    // Timers (the About monkey, "Mind = Blown") post their ticks through the same handle.
    app.set_handle(handle.clone());
    app.attach_highlighter(highlight::worker::spawn(move |reply| {
        handle.post_user_event(AppEvent::Highlight(reply)).is_ok()
    }));
    // The background worker (1 s tick): the check for external changes of the file, then the git
    // information (the git blame follows). It sleeps on a condition variable between ticks and is told to stop when the
    // loop ends.
    let background_handle = event_loop.handle();
    let worker = background::spawn(
        app.background_state(),
        vec![
            Box::new(ExternalChanges::starting_at(
                path.to_path_buf(),
                signature,
                Instant::now(),
            )),
            Box::new(GitInfo::new(path.to_path_buf())),
            Box::new(GitBlame::new(path.to_path_buf())),
        ],
        background::TICK,
        move |event| background_handle.post_user_event(event).is_ok(),
    );
    event_loop.spawn_input(CrosstermSource);
    let result = if exit_after_first_frame {
        event_loop.run(&mut ExitAfterFirstFrame::new(app))
    } else {
        event_loop.run(&mut app)
    };
    worker.shutdown();
    event_loop.into_backend().leave();
    result
}

/// Opens the chess game in place of the editor and runs it until the user leaves (Esc or the
/// "Close" item). The engine thread is told to stop first and joined last: ending its search takes
/// microseconds, so leaving never waits for the engine to finish thinking.
fn run_chess(path: &Path) -> io::Result<()> {
    let mut app = ChessApp::new();
    let mut terminal = Terminal::new()?;
    terminal.set_title(&window_title(path))?;
    let mut event_loop = EventLoop::new(terminal)?;
    app.set_engine(Box::new(engine_thread::spawn_for_app(event_loop.handle())));
    event_loop.spawn_input(CrosstermSource);
    let result = event_loop.run(&mut app);
    app.cancel_engine();
    event_loop.into_backend().leave();
    drop(app);
    result
}

/// Opens the paint app in place of the editor and runs it until the user leaves (Esc or the
/// "Close" item). The blink timer of the text cursor runs only in Text mode and is joined when
/// the app is dropped.
fn run_paint(path: &Path, document: PaintDocument) -> io::Result<()> {
    let mut app = PaintApp::new(document, path);
    app.set_clipboard(SharedClipboard::new(SystemClipboard::detect()));
    let mut terminal = Terminal::new()?;
    terminal.set_title(&window_title(path))?;
    let mut event_loop = EventLoop::new(terminal)?;
    app.set_handle(event_loop.handle());
    event_loop.spawn_input(CrosstermSource);
    let result = event_loop.run(&mut app);
    app.stop_timers();
    event_loop.into_backend().leave();
    drop(app);
    result
}
