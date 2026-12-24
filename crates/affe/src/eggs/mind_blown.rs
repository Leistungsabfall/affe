//! The "Mind = Blown" easter egg (`do_super_important_things` of
//! `149165e:src/util/super_important_modules/module1.py`): an ASCII star that explodes.
//!
//! Python called `show_message('!!! Error: Mind = Blown !!!', animation, toggle_interval=0.2)`:
//! a modal dialog with the frame in a label and a single *Close* button, whose update thread
//! replaced the text every 0.2 s. The list of texts is the 16 frames followed by 300 copies of the
//! last one (a minute at rest on the final frame, then the explosion starts over, because the
//! thread indexes the list modulo its length).
//!
//! The dialog has the same shape as the About dialog (see [`crate::dialogs::about`]): a igel
//! [`Dialog`] with a [`Label`] body and a *Close* button that closes the float (Esc closes it
//! too). The application owns the [`Animation`] and stops it as soon as the dialog is gone, so no
//! timer thread outlives the dialog.
//!
//! The trigger lives in [`crate::find::replace`]: the find text equals the replace text, matches
//! exist and *Match Case* is on.

use std::time::Duration;

use igel::widgets::{Button, Dialog, Label};
use igel::{Ui, WidgetId};

use crate::animation::Animation;

pub use super::mind_blown_frames::FRAMES;

/// The time between two frames (`toggle_interval=0.2`).
pub const FRAME_INTERVAL: Duration = Duration::from_millis(200);

/// The title of the dialog.
pub const TITLE: &str = "!!! Error: Mind = Blown !!!";

/// How often Python repeated the last frame (`for _ in range(300)`).
pub const LAST_FRAME_REPEATS: usize = 300;

/// The width of the label: Python asked for a dialog of preferred width 80, which leaves 76
/// columns for the text (border and padding take two each, as in the About dialog).
pub const TEXT_WIDTH: usize = 76;

/// What the label shows for a frame. The dialog is 80 columns wide whatever the frame is (the
/// Python dialog had a preferred width of 80), whereas igel sizes a dialog by its text: the first
/// line is padded to [`TEXT_WIDTH`] and longer lines are cut there (four frames have lines of 80
/// columns, which Python clipped).
pub fn display_text(frame: &str) -> String {
    let mut out = String::with_capacity(frame.len() + TEXT_WIDTH);
    for (i, line) in frame.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let cut = line
            .char_indices()
            .nth(TEXT_WIDTH)
            .map_or(line.len(), |(at, _)| at);
        out.push_str(&line[..cut]);
        if i == 0 {
            out.extend(std::iter::repeat_n(
                ' ',
                TEXT_WIDTH - line[..cut].chars().count(),
            ));
        }
    }
    out
}

/// The texts the animation cycles through, as [`display_text`] shows them: the [`FRAMES`] and
/// [`LAST_FRAME_REPEATS`] more copies of the last one.
pub fn frames() -> Vec<String> {
    let last = FRAMES[FRAMES.len() - 1];
    FRAMES
        .iter()
        .copied()
        .chain(std::iter::repeat_n(last, LAST_FRAME_REPEATS))
        .map(display_text)
        .collect()
}

/// The widgets of an open "Mind = Blown" dialog and its animation.
pub struct MindBlown {
    /// The dialog (the float root).
    pub dialog: WidgetId,
    /// The label that shows the current frame.
    pub label: WidgetId,
    /// Changes the frame every [`FRAME_INTERVAL`].
    pub animation: Animation,
}

/// Opens the dialog showing frame 0. The animation is not started: the application starts it
/// when it has an event loop to post the ticks to.
pub fn open<M: Clone + 'static>(ui: &mut Ui<M>, animation_id: u64) -> MindBlown {
    let animation = Animation::new(animation_id, frames(), FRAME_INTERVAL);
    let label = ui.add(Label::new(animation.current()));
    let close = ui.add(Button::<M>::new("Close").closes_float());
    let dialog = Dialog::<M>::new(TITLE, label, vec![close]);
    let options = dialog.float_options().disposing();
    let dialog = ui.add(dialog);
    ui.open_float(dialog, options);
    MindBlown {
        dialog,
        label,
        animation,
    }
}

#[cfg(test)]
mod tests;
