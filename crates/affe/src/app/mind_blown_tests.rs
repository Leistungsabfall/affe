//! The "Mind = Blown" easter egg driven through the whole application (Requirement 7.3): the
//! trigger, the animated modal dialog, its timer and its closing.

use std::path::PathBuf;

use igel::widgets::MemoryClipboard;
use igel::{App, Event, Key, KeyCode};

use super::{AffeApp, AppEvent, AppOptions};
use crate::clipboard::SharedClipboard;
use crate::eggs::mind_blown;
use crate::testutil::Harness;

const WIDTH: u16 = 100;
const HEIGHT: u16 = 44;

struct Fixture {
    h: Harness<AffeApp>,
}

impl Fixture {
    fn new(content: &str) -> Fixture {
        let app = AffeApp::new(AppOptions {
            path: PathBuf::from("notes.txt"),
            text: content.to_owned(),
            read_only: false,
            emoji: "🐵",
            clipboard: SharedClipboard::new(MemoryClipboard::new()),
        });
        Fixture {
            h: Harness::new(app, WIDTH, HEIGHT),
        }
    }

    /// Ctrl+R, the find and replace text and Match Case on (or off); the focus ends on the
    /// Match Case checkbox, where F4 and F5 work all the same.
    fn replace_setup(&mut self, find: &str, replace: &str, match_case: bool) {
        self.h.ctrl('r');
        self.h.type_text(replace);
        self.h.key(Key::plain(KeyCode::BackTab));
        self.h.type_text(find);
        self.h.press(KeyCode::Tab);
        if match_case {
            self.h.press_n(KeyCode::Tab, 3);
            self.h.press(KeyCode::Char(' '));
        }
    }

    /// The egg in the state most tests want: it is open.
    fn open() -> Fixture {
        let mut f = Fixture::new("foo foo\n");
        f.replace_setup("foo", "foo", true);
        f.h.press(KeyCode::F(4));
        assert!(f.h.app.mind_blown().is_some());
        f
    }

    fn screen(&self) -> String {
        self.h.lines().join("\n")
    }

    fn modal(&self) -> bool {
        self.h.app.ui().has_modal()
    }

    fn id(&self) -> u64 {
        self.h.app.mind_blown().unwrap().animation.id()
    }

    fn index(&self) -> usize {
        self.h.app.mind_blown().unwrap().animation.index()
    }

    fn tick(&mut self) {
        let id = self.id();
        self.h.send(Event::User(AppEvent::Tick(id)));
    }

    fn text(&self) -> String {
        self.h.app.editor().buffer().text()
    }
}

#[test]
fn equal_texts_with_matches_and_match_case_open_the_dialog_and_change_nothing() {
    let mut f = Fixture::new("foo foo\n");
    f.replace_setup("foo", "foo", true);
    f.h.press(KeyCode::F(4));
    assert!(f.h.app.mind_blown().is_some());
    assert!(f.modal());
    assert!(f.screen().contains(mind_blown::TITLE), "{}", f.screen());
    assert!(f.screen().contains("<Close>"));
    assert_eq!(f.text(), "foo foo\n");
}

#[test]
fn other_cases_replace_normally() {
    // Match Case off.
    let mut f = Fixture::new("foo foo\n");
    f.replace_setup("foo", "foo", false);
    f.h.press(KeyCode::F(4));
    assert!(f.h.app.mind_blown().is_none());
    assert!(!f.modal());

    // The texts differ.
    let mut f = Fixture::new("foo foo\n");
    f.replace_setup("foo", "bar", true);
    f.h.press(KeyCode::F(4));
    assert!(f.h.app.mind_blown().is_none());
    assert_eq!(f.text(), "bar foo\n");

    // No matches.
    let mut f = Fixture::new("abc\n");
    f.replace_setup("foo", "foo", true);
    f.h.press(KeyCode::F(4));
    assert!(f.h.app.mind_blown().is_none());
    assert!(!f.modal());

    // Match Case is on but the case differs: no match, so no egg.
    let mut f = Fixture::new("FOO\n");
    f.replace_setup("foo", "foo", true);
    f.h.press(KeyCode::F(5));
    assert!(f.h.app.mind_blown().is_none());
}

#[test]
fn replace_all_and_enter_in_the_replace_field_trigger_it_too() {
    let mut f = Fixture::new("foo foo\n");
    f.replace_setup("foo", "foo", true);
    f.h.press(KeyCode::F(5));
    assert!(f.h.app.mind_blown().is_some(), "Replace All (F5)");
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.mind_blown().is_none());
}

#[test]
fn the_frames_advance_on_injected_ticks_in_the_python_order() {
    let mut f = Fixture::open();
    assert_eq!(f.index(), 0);
    let first = f.screen();
    f.tick();
    assert_eq!(f.index(), 1);
    assert_ne!(f.screen(), first, "the screen shows the next frame");
    for _ in 0..14 {
        f.tick();
    }
    assert_eq!(f.index(), 15, "the last of the 16 frames");
    // The last frame is repeated 300 times, then the list wraps around to frame 0.
    let last = f.screen();
    for _ in 0..300 {
        f.tick();
    }
    assert_eq!(f.index(), 315);
    assert_eq!(f.screen(), last, "the last frame stays");
    f.tick();
    assert_eq!(f.index(), 0);
    assert_eq!(f.screen(), first);
}

#[test]
fn ticks_of_other_animations_do_nothing() {
    let mut f = Fixture::open();
    let id = f.id();
    assert!(!f.h.app.handle_event(Event::User(AppEvent::Tick(id + 100))));
    assert_eq!(f.index(), 0);
    assert!(f.h.app.handle_event(Event::User(AppEvent::Tick(id))));
    assert_eq!(f.index(), 1);
}

#[test]
fn esc_closes_it_and_late_ticks_are_ignored() {
    let mut f = Fixture::open();
    let id = f.id();
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.mind_blown().is_none(), "the animation is dropped");
    assert!(!f.modal());
    assert!(!f.screen().contains(mind_blown::TITLE));
    assert!(!f.h.app.handle_event(Event::User(AppEvent::Tick(id))));
}

#[test]
fn the_close_button_closes_it() {
    let mut f = Fixture::open();
    // The button is the only focusable widget of the dialog: Enter presses it.
    f.h.press(KeyCode::Enter);
    assert!(f.h.app.mind_blown().is_none());
    assert!(!f.modal());
}

#[test]
fn the_dialog_is_modal() {
    let mut f = Fixture::open();
    // Keys do not reach the editor or the toolbars behind it.
    f.h.type_text("xyz");
    f.h.press(KeyCode::F(5));
    f.h.ctrl('s');
    assert_eq!(f.text(), "foo foo\n");
    assert!(f.h.app.mind_blown().is_some(), "still open");
    assert!(f.modal());
    // And once more after closing: the same trigger opens a fresh dialog with a new id.
    let old = f.id();
    f.h.press(KeyCode::Esc);
    f.h.press(KeyCode::F(5));
    assert!(f.h.app.mind_blown().is_some());
    assert_ne!(f.id(), old);
    assert_eq!(f.index(), 0);
}

#[test]
fn the_timer_runs_only_while_the_dialog_is_open() {
    use igel::{EventLoop, TestBackend};
    // Without a handle nothing runs: ticks are injected.
    let f = Fixture::open();
    assert!(!f.h.app.mind_blown().unwrap().animation.is_running());

    // With the handle of an event loop the timer thread runs at 0.2 s and is gone after closing.
    let event_loop = EventLoop::<AppEvent, _>::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    let mut f = Fixture::new("foo foo\n");
    f.h.app.set_handle(event_loop.handle());
    f.replace_setup("foo", "foo", true);
    f.h.press(KeyCode::F(4));
    let egg = f.h.app.mind_blown().unwrap();
    assert!(egg.animation.is_running());
    assert_eq!(
        egg.animation.interval(),
        std::time::Duration::from_millis(200)
    );
    f.h.press(KeyCode::Esc);
    assert!(
        f.h.app.mind_blown().is_none(),
        "dropping the animation joins its thread"
    );
}

#[test]
fn the_frames_snapshot() {
    let mut f = Fixture::open();
    insta::assert_snapshot!("mind_blown_frame_0", f.screen());
    for _ in 0..11 {
        f.tick();
    }
    insta::assert_snapshot!("mind_blown_frame_11", f.screen());
}
