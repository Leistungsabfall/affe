//! The About dialog (`handle_about` of `149165e:src/handlers/actions.py`): an 80 columns wide ASCII monkey
//! that blinks and winks, the version line and the credit line.
//!
//! The dialog is a plain igel [`Dialog`] with a [`Label`] body and a *Close* button. The
//! application owns an [`Animation`] that swaps the label's text every 0.5 s (Python
//! `toggle_interval=0.5`) while the dialog is open: see [`About`].
//!
//! The four frames are the Python `monkey1` to `monkey4` strings, byte for byte (each starts with
//! a line break and ends with a line of four spaces, which `get_text` follows with `\n`). The
//! sequence of frames is the Python list of 21 texts that the update thread cycles through.

use std::time::Duration;

use igel::widgets::{Button, Dialog, Label};
use igel::{Ui, WidgetId};

use crate::animation::Animation;
use crate::cli::VERSION;

/// The time between two frames (`toggle_interval=0.5`).
pub const FRAME_INTERVAL: Duration = Duration::from_millis(500);

/// The title of the dialog.
pub const TITLE: &str = "About";

/// The credit line of `get_text`.
const CREATED_BY: &str = "Made with ♥ by Leistungsabfall.";

/// The width the credit line is right-aligned in (`80 - 4`), which is also the width of the widest
/// monkey line: with the dialog's frame and padding the dialog is 80 columns wide.
const TEXT_WIDTH: usize = 76;

/// `monkey1` of `handle_about`: the base frame, both eyes open.
pub const MONKEY1: &str = r#"
                     __,__
            .--.  .-"     "-.  .--.
           / .. \/  .-. .-.  \/ .. \
          | |  '|  /   Y   \  |'  | |
          | \   \  \ 0 | 0 /  /   / |
           \ '- ,\.-"`` ``"-./, -' /
            `'-' /_   ^ ^   _\ '-'`
            .--'|  \._   _./  |'--.
          /`    \   \ `~` /   /    `\
         /       '._ '---' _.'       \     The more features an application
        /           '~---~'   |       \    provides, the harder will people
       /        _.             \       \   actually start using it.
      /   .'-./`/        .'~'-.|\       \
     /   /    `\:       /      `\'.      \        - An unknown Monkey (2019)
    /   |       ;      |         '.`;    /
    \   \       ;      \           \/   /
     '.  \      ;       \       \   `  /
       '._'.     \       '.      |   ;/_
         /__>     '.       \_ _ _/   ,  '--.
       .'   '.   .-~~~~~-. /     |--'`~~-.  \
      // / .---'/  .-~~-._/ / / /---..__.'  /
     ((_(_/    /  /      (_(_(_(---.__    .'
               | |     _              `~~`
               | |     \'.
                \ '....' |
                 '.,___.'
    "#;

/// `monkey2` of `handle_about`: both eyes closed (the blink).
pub const MONKEY2: &str = r#"
                     __,__
            .--.  .-"     "-.  .--.
           / .. \/  .-. .-.  \/ .. \
          | |  '|  /   Y   \  |'  | |
          | \   \  \ - | - /  /   / |
           \ '- ,\.-"`` ``"-./, -' /
            `'-' /_   ^ ^   _\ '-'`
            .--'|  \._   _./  |'--.
          /`    \   \ `~` /   /    `\
         /       '._ '---' _.'       \     The more features an application
        /           '~---~'   |       \    provides, the harder will people
       /        _.             \       \   actually start using it.
      /   .'-./`/        .'~'-.|\       \
     /   /    `\:       /      `\'.      \        - An unknown Monkey (2019)
    /   |       ;      |         '.`;    /
    \   \       ;      \           \/   /
     '.  \      ;       \       \   `  /
       '._'.     \       '.      |   ;/_
         /__>     '.       \_ _ _/   ,  '--.
       .'   '.   .-~~~~~-. /     |--'`~~-.  \
      // / .---'/  .-~~-._/ / / /---..__.'  /
     ((_(_/    /  /      (_(_(_(---.__    .'
               | |     _              `~~`
               | |     \'.
                \ '....' |
                 '.,___.'
    "#;

/// `monkey3` of `handle_about`: the mouth is open (the monkey eats).
pub const MONKEY3: &str = r#"
                     __,__
            .--.  .-"     "-.  .--.
           / .. \/  .-. .-.  \/ .. \
          | |  '|  /   Y   \  |'  | |
          | \   \  \ 0 | 0 /  /   / |
           \ '- ,\.-"`` ``"-./, -' /
            `'-' /_   ^ ^   _\ '-'`
            .--'|  \._ _ _./  |'--.
          /`    \   \.-.  /   /    `\
         /       '._/  |-' _.'       \     The more features an application
        /          ;  /--~'   |       \    provides, the harder will people
       /        .'\|.-\--.     \       \   actually start using it.
      /   .'-. /.-.;\  |\|'~'-.|\       \
      \       `-./`|_\_/ `     `\'.      \        - An unknown Monkey (2019)
       '.      ;     ___)        '.`;    /
         '-.,_ ;     ___)          \/   /
          \   ``'------'\       \   `  /
           '.    \       '.      |   ;/_
         ___>     '.       \_ _ _/   ,  '--.
       .'   '.   .-~~~~~-. /     |--'`~~-.  \
      // / .---'/  .-~~-._/ / / /---..__.'  /
     ((_(_/    /  /      (_(_(_(---.__    .'
               | |     _              `~~`
               | |     \'.
                \ '....' |
                 '.,___.'
    "#;

/// `monkey4` of `handle_about`: the right eye is closed (the wink).
pub const MONKEY4: &str = r#"
                     __,__
            .--.  .-"     "-.  .--.
           / .. \/  .-. .-.  \/ .. \
          | |  '|  /   Y   \  |'  | |
          | \   \  \ 0 | - /  /   / |
           \ '- ,\.-"`` ``"-./, -' /
            `'-' /_   ^ ^   _\ '-'`
            .--'|  \._   _./  |'--.
          /`    \   \ `~` /   /    `\
         /       '._ '---' _.'       \     The more features an application
        /           '~---~'   |       \    provides, the harder will people
       /        _.             \       \   actually start using it.
      /   .'-./`/        .'~'-.|\       \
     /   /    `\:       /      `\'.      \        - An unknown Monkey (2019)
    /   |       ;      |         '.`;    /
    \   \       ;      \           \/   /
     '.  \      ;       \       \   `  /
       '._'.     \       '.      |   ;/_
         /__>     '.       \_ _ _/   ,  '--.
       .'   '.   .-~~~~~-. /     |--'`~~-.  \
      // / .---'/  .-~~-._/ / / /---..__.'  /
     ((_(_/    /  /      (_(_(_(---.__    .'
               | |     _              `~~`
               | |     \'.
                \ '....' |
                 '.,___.'
    "#;

/// The version line (`get_version_info()`).
pub fn version_info() -> String {
    format!("This is affe - a full-fledged editor (version {VERSION}).")
}

/// The text of one frame (`get_text`): the monkey, the version line, a blank line and the credit
/// line indented so that it ends in column 76.
pub fn frame_text(monkey: &str) -> String {
    let indentation = " ".repeat(TEXT_WIDTH - CREATED_BY.chars().count());
    format!(
        "{monkey}\n{version}\n\n{indentation}{CREATED_BY}",
        version = version_info()
    )
}

/// The frames in the order the animation shows them: the Python list `text1, text1, text2, text1,
/// ...`, 21 entries, mostly eyes open, with two blinks, a double blink, the eating monkey twice
/// and one wink.
pub fn frames() -> Vec<String> {
    let [t1, t2, t3, t4] = [MONKEY1, MONKEY2, MONKEY3, MONKEY4].map(frame_text);
    [
        &t1, &t1, &t2, &t1, &t1, &t1, &t1, &t2, &t1, &t2, &t1, &t1, &t1, &t1, &t3, &t3, &t1, &t1,
        &t4, &t1, &t1,
    ]
    .into_iter()
    .cloned()
    .collect()
}

/// The widgets of an open About dialog and its animation.
pub struct About {
    /// The dialog (the float root).
    pub dialog: WidgetId,
    /// The label that shows the current frame.
    pub label: WidgetId,
    /// Changes the frame every [`FRAME_INTERVAL`].
    pub animation: Animation,
}

/// Opens the About dialog showing frame 0. The animation is not started: the application starts
/// it when it has an event loop to post the ticks to.
pub fn open<M: Clone + 'static>(ui: &mut Ui<M>, animation_id: u64) -> About {
    let animation = Animation::new(animation_id, frames(), FRAME_INTERVAL);
    let label = ui.add(Label::new(animation.current()));
    let close = ui.add(Button::<M>::new("Close").closes_float());
    let dialog = Dialog::<M>::new(TITLE, label, vec![close]);
    let options = dialog.float_options().disposing();
    let dialog = ui.add(dialog);
    ui.open_float(dialog, options);
    About {
        dialog,
        label,
        animation,
    }
}
