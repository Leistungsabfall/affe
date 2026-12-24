//! A gallery of every Igel widget on one screen.
//!
//! Run with `cargo run -p igel --example gallery`.
//!
//! - `Tab` / `Shift+Tab` (or a click) move the focus: Ok, Cancel and Open dialog buttons, the
//!   Match Case checkbox, the text input, the scroll view.
//! - Buttons and the checkbox: Enter or Space (or a click). The text input: type, arrows,
//!   Shift+arrows to select, Ctrl+A, Ctrl+Z / Ctrl+Y, Ctrl+C / Ctrl+X / Ctrl+V (an in-memory
//!   clipboard), double-click a word, drag to select.
//! - The scroll view: Up/Down, PgUp/PgDn, Home/End, the mouse wheel.
//! - `F7` opens the menu bar (Left/Right switch menus, Up/Down select, Enter chooses, Esc goes back
//!   and closes); you can also click the titles. `View > git blame` changes its own text.
//! - `F2` opens a modal dialog (Left/Right/Tab move between its buttons, Esc closes it).
//! - `F4` opens a scrollable read-only dialog (PgUp/PgDn scroll; Enter, Space, Esc, Backspace close).
//! - `F3` toggles a completion popup at the input's cursor (Up/Down select, Enter inserts, Esc
//!   closes).
//! - `Ctrl+Q` quits.

use std::io;

use igel::widgets::{
    Button, Checkbox, Dialog, Frame, Label, LineInput, ListPopup, MemoryClipboard, Menu,
    MenuBarHandle, MenuItem, ScrollView, add_menu_bar, default_stylesheet, open_message_dialog,
};
use igel::{
    CrosstermSource, Dimension, EventLoop, EventResult, FloatOptions, HSplit, InputEvent, Key,
    KeyCode, Placement, Terminal, Ui, VSplit, WidgetId,
};

/// What the widgets tell the application.
#[derive(Clone, Debug)]
enum Msg {
    Button(&'static str),
    OpenDialog,
    MatchCase(bool),
    Text(String),
    Menu(&'static str),
    ToggleBlame,
    Dialog(&'static str),
    About,
    Quit,
    MenuClosed,
}

const WORDS: &[&str] = &[
    "alpha", "alphabet", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota",
    "kappa", "lambda", "mu", "nu", "xi", "omicron", "pi", "rho", "sigma", "tau", "upsilon", "phi",
    "chi", "psi", "omega", "widget", "window", "wide", "wizard",
];

const README: &str = "\
Igel gallery - the scrollable text view\n\
\n\
This is a ScrollView: read-only text with a one-column scrollbar on the right. Long lines are \
wrapped to the width of the view, including wide characters such as \u{4e16}\u{754c}.\n\
\n\
Keys: Up/Down scroll by a line, PgUp/PgDn by a page, Home/End jump to the ends, and the mouse \
wheel scrolls three lines per step. Enter, Space, Esc and Backspace are not used by the view: \
a surrounding Dialog (F4) closes on them.\n\
\n\
Line 8\nLine 9\nLine 10\nLine 11\nLine 12\nLine 13\nLine 14\nLine 15\nLine 16\nLine 17\nLine 18\n\
Line 19\nLine 20\nLine 21\nLine 22\nLine 23\nLine 24\nLine 25\nThe end.";

fn menus() -> Vec<Menu<Msg>> {
    vec![
        Menu::new("File")
            .item(MenuItem::action("New", Msg::Menu("File > New")).shortcut("Ctrl+N"))
            .item(MenuItem::action("Open", Msg::Menu("File > Open")).shortcut("Ctrl+O"))
            .separator()
            .item(MenuItem::action("Locked", Msg::Menu("never")).disabled())
            .separator()
            .item(MenuItem::action("Exit", Msg::Quit).shortcut("Ctrl+Q")),
        Menu::new("Edit")
            .item(MenuItem::action("Undo", Msg::Menu("Edit > Undo")).shortcut("Ctrl+Z"))
            .item(MenuItem::action("Redo", Msg::Menu("Edit > Redo")).shortcut("Ctrl+Y")),
        Menu::new("View")
            .item(MenuItem::action("[ ] git blame", Msg::ToggleBlame).shortcut("Ctrl+B")),
        Menu::new("Help").item(MenuItem::action("About", Msg::About)),
    ]
}

fn spacer(ui: &mut Ui<Msg>) -> WidgetId {
    ui.add(Label::new(" "))
}

struct Gallery {
    ui: Ui<Msg>,
}

fn build() -> Gallery {
    let mut ui: Ui<Msg> = Ui::new();
    let mut sheet = default_stylesheet();
    sheet
        .add_rule("status", "#fff bg:#444")
        .expect("valid rule");
    ui.set_stylesheet(sheet);

    let menu = add_menu_bar(&mut ui, menus());
    menu.set_toggle_key(Some(Key::plain(KeyCode::F(7))));
    menu.set_close_message(Some(Msg::MenuClosed));

    // Controls frame.
    let label = ui.add(Label::new(
        "A Label: static, multi-line\nand wide-character aware \u{4e16}\u{754c}",
    ));
    let ok = ui.add(Button::new("Ok").on_press(Msg::Button("Ok")));
    let cancel = ui.add(Button::new("Cancel").on_press(Msg::Button("Cancel")));
    let open = ui.add(Button::new("Open dialog").on_press(Msg::OpenDialog));
    let (s1, s2) = (spacer(&mut ui), spacer(&mut ui));
    let buttons = ui.add(
        VSplit::new()
            .auto(ok)
            .auto(s1)
            .auto(cancel)
            .auto(s2)
            .auto(open),
    );
    let check = ui.add(Checkbox::new("Match Case").on_toggle(Msg::MatchCase));
    let prompt = ui.add(Label::new("Name: "));
    let input = ui.add(
        LineInput::with_text("hello wide world \u{4e16}\u{754c}")
            .with_clipboard(MemoryClipboard::new())
            .on_change(|t| Msg::Text(t.to_owned()))
            .width(30),
    );
    let input_row = ui.add(VSplit::new().auto(prompt).child(input, Dimension::fill()));
    let controls = ui.add(
        HSplit::new()
            .auto(label)
            .auto(buttons)
            .auto(check)
            .auto(input_row),
    );
    let controls_frame = ui.add(Frame::new(controls).title("Controls"));

    // Scroll view frame.
    let scroll = ui.add(ScrollView::new(README));
    let scroll_frame = ui.add(Frame::new(scroll).title("ScrollView"));

    let status = ui.add(
        Label::new(" F2 dialog | F3 popup | F4 scrollable dialog | F7 menu | Ctrl+Q quit")
            .class("status"),
    );
    let root = ui.add(
        HSplit::new()
            .child(menu.bar, Dimension::fixed(1))
            .auto(controls_frame)
            .child(scroll_frame, Dimension::fill())
            .child(status, Dimension::fixed(1)),
    );
    ui.set_root(root);
    ui.focus(ok);

    let popup = ui.add(ListPopup::<Msg>::new(
        WORDS.iter().map(|w| (*w).to_owned()).collect(),
    ));
    install_handlers(&mut ui, menu, status, input, popup);
    Gallery { ui }
}

/// Opens a dialog with a scrollable body and a Close button.
fn open_scroll_dialog(ui: &mut Ui<Msg>) {
    let body = ui.add(ScrollView::new(README).preferred_size(64, 14));
    let close = ui.add(Button::new("Close").closes_float());
    let dialog = Dialog::new("Readme", body, vec![close]);
    let options = dialog.float_options().disposing();
    let dialog = ui.add(dialog);
    ui.open_float(dialog, options);
}

fn install_handlers(
    ui: &mut Ui<Msg>,
    menu: MenuBarHandle<Msg>,
    status: WidgetId,
    input: WidgetId,
    popup: WidgetId,
) {
    let blame = std::cell::Cell::new(false);
    let handle = menu.clone();
    ui.set_message_handler(move |msg, ui| {
        let text = match msg {
            Msg::Button(name) => format!("button {name} pressed"),
            Msg::OpenDialog => {
                open_message_dialog(
                    ui,
                    "Question",
                    "Do you want to continue?\nEsc closes this dialog.",
                    &[
                        ("Yes", Some(Msg::Dialog("Yes"))),
                        ("No", Some(Msg::Dialog("No"))),
                        ("Cancel", None),
                    ],
                );
                "dialog opened".to_owned()
            }
            Msg::MatchCase(on) => format!("Match Case = {on}"),
            Msg::Text(t) => {
                // Keep an open popup filtered by the text typed so far.
                if ui.is_float_open(popup) {
                    let prefix = t.rsplit(' ').next().unwrap_or("").to_lowercase();
                    let items: Vec<String> = WORDS
                        .iter()
                        .filter(|w| w.starts_with(&prefix))
                        .map(|w| (*w).to_owned())
                        .collect();
                    if let Some(p) = ui.get_mut::<ListPopup<Msg>>(popup) {
                        p.set_items(items);
                    }
                }
                format!("text = {t:?}")
            }
            Msg::Menu(path) => format!("menu: {path}"),
            Msg::ToggleBlame => {
                blame.set(!blame.get());
                handle.set_item_label(
                    2,
                    0,
                    if blame.get() {
                        "[*] git blame"
                    } else {
                        "[ ] git blame"
                    },
                );
                format!("git blame = {}", blame.get())
            }
            Msg::Dialog(choice) => format!("dialog answered {choice}"),
            Msg::About => {
                open_message_dialog(
                    ui,
                    "About",
                    "Igel widget gallery\nMade with Igel.",
                    &[("Close", None)],
                );
                "about".to_owned()
            }
            Msg::Quit => {
                ui.quit();
                "quit".to_owned()
            }
            Msg::MenuClosed => "menu closed".to_owned(),
        };
        if let Some(label) = ui.get_mut::<Label>(status) {
            label.set_text(&format!(" {text}"));
        }
    });

    ui.set_fallback(move |event, ui| {
        let InputEvent::Key(key) = event else {
            return EventResult::Ignored;
        };
        let popup_open = ui.is_float_open(popup);
        match key.code {
            KeyCode::Char('q') if *key == Key::ctrl(KeyCode::Char('q')) => ui.quit(),
            KeyCode::F(2) => ui.emit(Msg::OpenDialog),
            KeyCode::F(4) => open_scroll_dialog(ui),
            KeyCode::F(7) => menu.toggle(ui),
            KeyCode::F(3) => {
                if !ui.close_float(popup) {
                    ui.open_float(popup, FloatOptions::popup(Placement::Cursor));
                    ui.focus(input);
                }
            }
            KeyCode::Down if popup_open => {
                if let Some(p) = ui.get_mut::<ListPopup<Msg>>(popup) {
                    p.select_next();
                }
            }
            KeyCode::Up if popup_open => {
                if let Some(p) = ui.get_mut::<ListPopup<Msg>>(popup) {
                    p.select_prev();
                }
            }
            KeyCode::Enter if popup_open => {
                let word = ui
                    .get::<ListPopup<Msg>>(popup)
                    .and_then(|p| p.selected_item().map(str::to_owned));
                if let (Some(word), Some(field)) = (word, ui.get_mut::<LineInput<Msg>>(input)) {
                    let text = field.text();
                    let head = text
                        .rsplit_once(' ')
                        .map_or(String::new(), |(h, _)| format!("{h} "));
                    field.set_text(&format!("{head}{word}"));
                }
                ui.close_float(popup);
            }
            KeyCode::Esc if popup_open => {
                ui.close_float(popup);
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    });
}

fn main() -> io::Result<()> {
    let mut gallery = build();
    let mut terminal = Terminal::new()?;
    terminal.set_title("igel gallery")?;
    let mut event_loop = EventLoop::new(terminal)?;
    event_loop.spawn_input(CrosstermSource);
    let result = event_loop.run(&mut gallery.ui);
    let mut terminal = event_loop.into_backend();
    terminal.leave();
    result
}
