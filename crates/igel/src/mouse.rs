//! Mouse events and the double-click detector.
//!
//! Igel enables button-event tracking (`?1002`) with SGR coordinates (`?1006`), so the terminal
//! reports button presses, releases, drags (motion while a button is held) and wheel steps.
//! crossterm does not timestamp events, so the input thread stamps each [`MouseEvent`] with an
//! [`Instant`] when it is received; everything that needs time (the double-click window, the
//! editor's wheel acceleration) works from these stamps and is therefore testable without a clock.
//!
//! Coordinates are 0-based `(x, y)` cell positions. Horizontal wheel events are dropped (Affe has
//! no use for them).

use std::time::{Duration, Instant};

use crossterm::event as ct;

use crate::key::Modifiers;

/// The window within which a second click counts as a double click (0.3 s, as in the Python
/// editor).
pub const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(300);

/// A mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// The primary button.
    Left,
    /// The wheel button.
    Middle,
    /// The secondary button.
    Right,
}

/// The direction of a wheel step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WheelDirection {
    /// Away from the user: content scrolls up.
    Up,
    /// Towards the user: content scrolls down.
    Down,
}

/// What happened with the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseKind {
    /// A button was pressed.
    Down(MouseButton),
    /// A button was released.
    Up(MouseButton),
    /// The pointer moved with a button held.
    Drag(MouseButton),
    /// The pointer moved with no button held (not reported by `?1002` terminals; kept for
    /// completeness).
    Moved,
    /// The wheel turned `count` steps. The event loop merges consecutive wheel events of the same
    /// direction, modifiers and position into one event with a larger `count`; a single wheel
    /// event from the terminal has `count == 1`.
    Wheel {
        /// The direction.
        direction: WheelDirection,
        /// The number of merged steps, at least 1.
        count: u32,
    },
}

/// A timestamped mouse event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    /// What happened.
    pub kind: MouseKind,
    /// Column of the pointer (0-based).
    pub x: u16,
    /// Row of the pointer (0-based).
    pub y: u16,
    /// The held modifiers.
    pub mods: Modifiers,
    /// When the input thread received the event. For a merged wheel event this is the time of the
    /// *last* merged step.
    pub time: Instant,
}

impl MouseEvent {
    /// Whether `next` can be folded into `self`: both are wheel events of the same direction with
    /// the same modifiers over the same cell.
    ///
    /// The cell is compared (rather than ignored) because the event is routed to the widget under
    /// the pointer; steps over different widgets must not be merged into one.
    pub fn can_merge_wheel(&self, next: &MouseEvent) -> bool {
        match (self.kind, next.kind) {
            (MouseKind::Wheel { direction: a, .. }, MouseKind::Wheel { direction: b, .. }) => {
                a == b && self.mods == next.mods && self.x == next.x && self.y == next.y
            }
            _ => false,
        }
    }

    /// Folds the wheel event `next` into `self` (adding the counts and taking its time). Returns
    /// `false` and changes nothing if [`MouseEvent::can_merge_wheel`] does not hold.
    pub fn merge_wheel(&mut self, next: &MouseEvent) -> bool {
        if !self.can_merge_wheel(next) {
            return false;
        }
        if let (
            MouseKind::Wheel { count, .. },
            MouseKind::Wheel {
                count: next_count, ..
            },
        ) = (&mut self.kind, next.kind)
        {
            *count = count.saturating_add(next_count);
        }
        self.time = next.time;
        true
    }
}

fn button(b: ct::MouseButton) -> MouseButton {
    match b {
        ct::MouseButton::Left => MouseButton::Left,
        ct::MouseButton::Middle => MouseButton::Middle,
        ct::MouseButton::Right => MouseButton::Right,
    }
}

/// Converts a crossterm mouse event, stamping it with `time`. Horizontal wheel events yield `None`.
pub fn normalize_mouse(event: ct::MouseEvent, time: Instant) -> Option<MouseEvent> {
    let kind = match event.kind {
        ct::MouseEventKind::Down(b) => MouseKind::Down(button(b)),
        ct::MouseEventKind::Up(b) => MouseKind::Up(button(b)),
        ct::MouseEventKind::Drag(b) => MouseKind::Drag(button(b)),
        ct::MouseEventKind::Moved => MouseKind::Moved,
        ct::MouseEventKind::ScrollUp => MouseKind::Wheel {
            direction: WheelDirection::Up,
            count: 1,
        },
        ct::MouseEventKind::ScrollDown => MouseKind::Wheel {
            direction: WheelDirection::Down,
            count: 1,
        },
        ct::MouseEventKind::ScrollLeft | ct::MouseEventKind::ScrollRight => return None,
    };
    Some(MouseEvent {
        kind,
        x: event.column,
        y: event.row,
        mods: Modifiers::from_crossterm(event.modifiers),
        time,
    })
}

#[derive(Clone, Copy, Debug)]
struct Click {
    button: MouseButton,
    x: u16,
    y: u16,
    time: Instant,
}

/// Detects double clicks from timestamped clicks. It is pure: it never reads the clock.
///
/// Rules (these follow the Python editor, which compares two consecutive mouse-up times, with one
/// tightening):
///
/// - a click is a double click if the previous click was **strictly less than** the window (0.3 s)
///   ago, with the **same button on the same cell** (the Python code ignored button and position;
///   a "double click" whose pointer moved is not one);
/// - every click, double or not, becomes the new reference. A third quick click is therefore
///   another double click, exactly like the Python editor (re-selecting the word is idempotent).
///
/// Feed it the mouse-up events, as the Python editor does (see [`DoubleClickDetector::observe`]).
#[derive(Clone, Debug)]
pub struct DoubleClickDetector {
    window: Duration,
    last: Option<Click>,
}

impl Default for DoubleClickDetector {
    fn default() -> Self {
        DoubleClickDetector::new()
    }
}

impl DoubleClickDetector {
    /// A detector with the standard 0.3 s window.
    pub fn new() -> DoubleClickDetector {
        DoubleClickDetector::with_window(DOUBLE_CLICK_WINDOW)
    }

    /// A detector with a custom window.
    pub fn with_window(window: Duration) -> DoubleClickDetector {
        DoubleClickDetector { window, last: None }
    }

    /// Registers a click and returns whether it is a double click.
    ///
    /// A timestamp earlier than the previous click's (clock going backwards) is never a double
    /// click.
    pub fn register_click(&mut self, button: MouseButton, x: u16, y: u16, time: Instant) -> bool {
        let double = self.last.is_some_and(|last| {
            last.button == button
                && last.x == x
                && last.y == y
                && time
                    .checked_duration_since(last.time)
                    .is_some_and(|elapsed| elapsed < self.window)
        });
        self.last = Some(Click { button, x, y, time });
        double
    }

    /// Registers the click contained in a mouse-up event and returns whether it is a double
    /// click. Other events (including mouse-down) are ignored and return `false`.
    pub fn observe(&mut self, event: &MouseEvent) -> bool {
        match event.kind {
            MouseKind::Up(b) => self.register_click(b, event.x, event.y, event.time),
            _ => false,
        }
    }

    /// Forgets the previous click.
    pub fn reset(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn wheel(dir: WheelDirection, x: u16, y: u16, time: Instant) -> MouseEvent {
        MouseEvent {
            kind: MouseKind::Wheel {
                direction: dir,
                count: 1,
            },
            x,
            y,
            mods: Modifiers::NONE,
            time,
        }
    }

    #[test]
    fn double_click_within_window() {
        let t0 = Instant::now();
        let mut d = DoubleClickDetector::new();
        assert!(
            !d.register_click(MouseButton::Left, 3, 4, t0),
            "first click"
        );
        assert!(d.register_click(MouseButton::Left, 3, 4, at(t0, 299)));
    }

    #[test]
    fn window_is_strictly_less_than_300ms() {
        let t0 = Instant::now();
        let mut d = DoubleClickDetector::new();
        d.register_click(MouseButton::Left, 3, 4, t0);
        assert!(!d.register_click(MouseButton::Left, 3, 4, at(t0, 300)));
        // The slow click became the new reference.
        assert!(d.register_click(MouseButton::Left, 3, 4, at(t0, 400)));
    }

    #[test]
    fn different_cell_or_button_is_not_a_double_click() {
        let t0 = Instant::now();
        let mut d = DoubleClickDetector::new();
        d.register_click(MouseButton::Left, 3, 4, t0);
        assert!(!d.register_click(MouseButton::Left, 4, 4, at(t0, 50)));
        assert!(!d.register_click(MouseButton::Left, 4, 5, at(t0, 100)));
        assert!(!d.register_click(MouseButton::Right, 4, 5, at(t0, 150)));
        assert!(d.register_click(MouseButton::Right, 4, 5, at(t0, 200)));
    }

    #[test]
    fn third_quick_click_is_another_double_click() {
        let t0 = Instant::now();
        let mut d = DoubleClickDetector::new();
        assert!(!d.register_click(MouseButton::Left, 1, 1, t0));
        assert!(d.register_click(MouseButton::Left, 1, 1, at(t0, 100)));
        assert!(d.register_click(MouseButton::Left, 1, 1, at(t0, 200)));
    }

    #[test]
    fn reset_and_backwards_time() {
        let t0 = Instant::now();
        let mut d = DoubleClickDetector::new();
        d.register_click(MouseButton::Left, 1, 1, at(t0, 100));
        assert!(
            !d.register_click(MouseButton::Left, 1, 1, t0),
            "earlier timestamp"
        );
        d.reset();
        assert!(!d.register_click(MouseButton::Left, 1, 1, at(t0, 10)));
    }

    #[test]
    fn custom_window() {
        let t0 = Instant::now();
        let mut d = DoubleClickDetector::with_window(Duration::from_millis(100));
        d.register_click(MouseButton::Left, 0, 0, t0);
        assert!(!d.register_click(MouseButton::Left, 0, 0, at(t0, 150)));
    }

    #[test]
    fn observe_counts_only_mouse_up() {
        let t0 = Instant::now();
        let mk = |kind, ms| MouseEvent {
            kind,
            x: 5,
            y: 6,
            mods: Modifiers::NONE,
            time: at(t0, ms),
        };
        let mut d = DoubleClickDetector::new();
        assert!(!d.observe(&mk(MouseKind::Down(MouseButton::Left), 0)));
        assert!(!d.observe(&mk(MouseKind::Up(MouseButton::Left), 10)));
        assert!(!d.observe(&mk(MouseKind::Down(MouseButton::Left), 100)));
        assert!(d.observe(&mk(MouseKind::Up(MouseButton::Left), 110)));
        assert!(!d.observe(&mk(MouseKind::Drag(MouseButton::Left), 120)));
    }

    #[test]
    fn crossterm_mouse_events_are_converted_and_stamped() {
        let t = Instant::now();
        let raw = |kind, m| ct::MouseEvent {
            kind,
            column: 7,
            row: 9,
            modifiers: m,
        };
        let down = normalize_mouse(
            raw(
                ct::MouseEventKind::Down(ct::MouseButton::Left),
                ct::KeyModifiers::CONTROL,
            ),
            t,
        )
        .unwrap();
        assert_eq!(down.kind, MouseKind::Down(MouseButton::Left));
        assert_eq!((down.x, down.y, down.time), (7, 9, t));
        assert_eq!(down.mods, Modifiers::CTRL);
        let up =
            normalize_mouse(raw(ct::MouseEventKind::ScrollUp, ct::KeyModifiers::NONE), t).unwrap();
        assert_eq!(
            up.kind,
            MouseKind::Wheel {
                direction: WheelDirection::Up,
                count: 1
            }
        );
        let drag = normalize_mouse(
            raw(
                ct::MouseEventKind::Drag(ct::MouseButton::Right),
                ct::KeyModifiers::NONE,
            ),
            t,
        )
        .unwrap();
        assert_eq!(drag.kind, MouseKind::Drag(MouseButton::Right));
        assert!(
            normalize_mouse(
                raw(ct::MouseEventKind::ScrollLeft, ct::KeyModifiers::NONE),
                t
            )
            .is_none()
        );
    }

    #[test]
    fn wheel_merging_rules() {
        let t0 = Instant::now();
        let mut a = wheel(WheelDirection::Down, 1, 2, t0);
        assert!(a.merge_wheel(&wheel(WheelDirection::Down, 1, 2, at(t0, 5))));
        assert!(a.merge_wheel(&wheel(WheelDirection::Down, 1, 2, at(t0, 9))));
        assert_eq!(
            a.kind,
            MouseKind::Wheel {
                direction: WheelDirection::Down,
                count: 3
            }
        );
        assert_eq!(a.time, at(t0, 9), "time of the last merged step");

        let before = a;
        assert!(!a.merge_wheel(&wheel(WheelDirection::Up, 1, 2, at(t0, 10))));
        assert!(!a.merge_wheel(&wheel(WheelDirection::Down, 2, 2, at(t0, 10))));
        let mut ctrl = wheel(WheelDirection::Down, 1, 2, at(t0, 10));
        ctrl.mods = Modifiers::CTRL;
        assert!(!a.merge_wheel(&ctrl));
        assert_eq!(a, before, "failed merges change nothing");
    }
}
