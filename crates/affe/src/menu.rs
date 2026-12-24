//! The main menu (`149165e:src/menus/main_menu.py`): File, Edit, View and Help.
//!
//! The labels are the Python strings **character for character**, including the padding that
//! lines the shortcuts up (`'Save             (Ctrl+S)'`) and the trailing spaces of the Help
//! items. A `-` item of Python (a disabled item that draws a rule) is a [`Menu::separator`].
//!
//! Choosing an item emits the [`Msg`] of the action; [`AffeApp`](crate::app::AffeApp) carries it
//! out against the editor, exactly as it does for the shortcut that has the same effect. Restore
//! from git and git blame emit [`Msg::GitRevert`] and [`Msg::GitBlameToggle`]; the label of the
//! blame item shows its state (`[*]`/`[ ]`, see [`git_blame_label`]).

use igel::widgets::{Menu, MenuItem};

use crate::app::Msg;
use crate::dialogs::HelpPage;
use crate::editor::EditorCommand;

/// The index of the File menu.
pub const FILE: usize = 0;
/// The index of the Edit menu.
pub const EDIT: usize = 1;
/// The index of the View menu.
pub const VIEW: usize = 2;
/// The index of the Help menu.
pub const HELP: usize = 3;

/// Where the `[ ] git blame (Ctrl+B)` item is: `(menu, item)`.
pub const GIT_BLAME_ITEM: (usize, usize) = (VIEW, 0);

/// The label of the git blame item without the check box: the Python label is
/// `'[' + ('*' or ' ') + ('] git blame (Ctrl+B)')`.
const GIT_BLAME_REST: &str = "] git blame (Ctrl+B)";

/// The label of the git blame item: `[*] git blame (Ctrl+B)` while blame is active, else
/// `[ ] git blame (Ctrl+B)` (`update_menu_item` of `handle_toggle_git_blame`).
pub fn git_blame_label(active: bool) -> String {
    format!("[{}{GIT_BLAME_REST}", if active { '*' } else { ' ' })
}

fn item(label: &str, message: Msg) -> MenuItem<Msg> {
    MenuItem::action(label, message)
}

fn command(label: &str, command: EditorCommand) -> MenuItem<Msg> {
    item(label, Msg::Command(command))
}

/// The four menus, with the git blame item unchecked.
pub fn main_menu() -> Vec<Menu<Msg>> {
    let file = Menu::new("File")
        .item(item("Save             (Ctrl+S)", Msg::Save))
        .separator()
        .item(item("Restore from git (Ctrl+G)", Msg::GitRevert))
        .separator()
        .item(item("Exit             (Esc)", Msg::RequestExit));
    let edit = Menu::new("Edit")
        .item(command("Undo                (Ctrl+Z)", EditorCommand::Undo))
        .item(command("Redo                (Ctrl+Y)", EditorCommand::Redo))
        .separator()
        .item(command("Cut                 (Ctrl+X)", EditorCommand::Cut))
        .item(command("Copy                (Ctrl+C)", EditorCommand::Copy))
        .item(command(
            "Paste               (Ctrl+V)",
            EditorCommand::Paste,
        ))
        .item(command(
            "Select All          (Ctrl+A)",
            EditorCommand::SelectAll,
        ))
        .separator()
        .item(item("Find                (Ctrl+F)", Msg::OpenFind))
        .item(item("Replace             (Ctrl+R)", Msg::OpenReplace))
        .separator()
        .item(command(
            "Comment/Uncomment   (Ctrl+K)",
            EditorCommand::ToggleComment,
        ))
        .item(command(
            "Select current word (Ctrl+W)",
            EditorCommand::SelectWord,
        ))
        .item(command(
            "Jump to new line    (Ctrl+N)",
            EditorCommand::JumpToNewLine,
        ))
        .item(command(
            "Toggle case         (Ctrl+T)",
            EditorCommand::ToggleCase,
        ))
        .separator()
        .item(command(
            "Move selection up   (Ctrl+Up)",
            EditorCommand::MoveLinesUp,
        ))
        .item(command(
            "Move selection down (Ctrl+Down)",
            EditorCommand::MoveLinesDown,
        ));
    let view = Menu::new("View").item(item(&git_blame_label(false), Msg::GitBlameToggle));
    let help = Menu::new("Help")
        .item(item(
            "Readme (F12)        ",
            Msg::ShowHelp(HelpPage::Readme),
        ))
        .item(item(
            "Changelog           ",
            Msg::ShowHelp(HelpPage::Changelog),
        ))
        .item(item(
            "License             ",
            Msg::ShowHelp(HelpPage::License),
        ))
        .item(item(
            "Third-party-licenses",
            Msg::ShowHelp(HelpPage::ThirdPartyLicenses),
        ))
        .item(item("About               ", Msg::ShowAbout));
    vec![file, edit, view, help]
}

#[cfg(test)]
mod tests {
    use igel::widgets::{Label, add_menu_bar};
    use igel::{Buffer, Event, Key, KeyCode, Ui};

    use super::*;

    #[test]
    fn git_blame_label_toggles_the_check_box_only() {
        assert_eq!(git_blame_label(false), "[ ] git blame (Ctrl+B)");
        assert_eq!(git_blame_label(true), "[*] git blame (Ctrl+B)");
    }

    #[test]
    fn menus_have_the_python_titles_and_item_counts() {
        let menus = main_menu();
        let shape: Vec<(&str, usize)> =
            menus.iter().map(|m| (m.title(), m.items().len())).collect();
        assert_eq!(shape, [("File", 5), ("Edit", 18), ("View", 1), ("Help", 5)]);
    }

    #[test]
    fn git_blame_item_is_where_the_constant_says() {
        let menus = main_menu();
        let item = &menus[GIT_BLAME_ITEM.0].items()[GIT_BLAME_ITEM.1];
        assert_eq!(item.label(), Some("[ ] git blame (Ctrl+B)"));
    }

    /// Every label of `149165e:src/menus/main_menu.py`, with `-` for the separators.
    #[test]
    fn labels_are_the_python_strings() {
        let menus = main_menu();
        let labels: Vec<Vec<&str>> = menus
            .iter()
            .map(|m| m.items().iter().map(|i| i.label().unwrap_or("-")).collect())
            .collect();
        let expected: Vec<Vec<&str>> = vec![
            vec![
                "Save             (Ctrl+S)",
                "-",
                "Restore from git (Ctrl+G)",
                "-",
                "Exit             (Esc)",
            ],
            vec![
                "Undo                (Ctrl+Z)",
                "Redo                (Ctrl+Y)",
                "-",
                "Cut                 (Ctrl+X)",
                "Copy                (Ctrl+C)",
                "Paste               (Ctrl+V)",
                "Select All          (Ctrl+A)",
                "-",
                "Find                (Ctrl+F)",
                "Replace             (Ctrl+R)",
                "-",
                "Comment/Uncomment   (Ctrl+K)",
                "Select current word (Ctrl+W)",
                "Jump to new line    (Ctrl+N)",
                "Toggle case         (Ctrl+T)",
                "-",
                "Move selection up   (Ctrl+Up)",
                "Move selection down (Ctrl+Down)",
            ],
            vec!["[ ] git blame (Ctrl+B)"],
            vec![
                "Readme (F12)        ",
                "Changelog           ",
                "License             ",
                "Third-party-licenses",
                "About               ",
            ],
        ];
        assert_eq!(labels, expected);
    }

    /// Opens menu `menu`, moves to item `item` with Down and presses Enter; returns what the
    /// menu emitted.
    fn choose(menu: usize, item: usize) -> Vec<Msg> {
        let mut ui: Ui<Msg> = Ui::new();
        let handle = add_menu_bar(&mut ui, main_menu());
        let body = ui.add(Label::new("body"));
        let root = ui.add(
            igel::HSplit::new()
                .child(handle.bar, igel::Dimension::fixed(1))
                .child(body, igel::Dimension::fill()),
        );
        ui.set_root(root);
        ui.render(&mut Buffer::new(60, 30));
        assert!(handle.open(&mut ui, menu));
        for _ in 0..40 {
            if handle.state().1 == Some(item) {
                break;
            }
            ui.dispatch(Event::<()>::Key(Key::plain(KeyCode::Down)));
        }
        assert_eq!(handle.state(), (Some(menu), Some(item)));
        ui.dispatch(Event::<()>::Key(Key::plain(KeyCode::Enter)));
        assert!(!handle.is_open(&ui), "choosing an item closes the menu");
        ui.take_messages()
    }

    /// Every enabled item emits the message of its action, and the separators cannot be chosen.
    #[test]
    fn every_item_emits_the_message_of_its_action() {
        use EditorCommand as C;
        let cases: [(usize, usize, Msg); 23] = [
            (FILE, 0, Msg::Save),
            (FILE, 2, Msg::GitRevert),
            (FILE, 4, Msg::RequestExit),
            (EDIT, 0, Msg::Command(C::Undo)),
            (EDIT, 1, Msg::Command(C::Redo)),
            (EDIT, 3, Msg::Command(C::Cut)),
            (EDIT, 4, Msg::Command(C::Copy)),
            (EDIT, 5, Msg::Command(C::Paste)),
            (EDIT, 6, Msg::Command(C::SelectAll)),
            (EDIT, 8, Msg::OpenFind),
            (EDIT, 9, Msg::OpenReplace),
            (EDIT, 11, Msg::Command(C::ToggleComment)),
            (EDIT, 12, Msg::Command(C::SelectWord)),
            (EDIT, 13, Msg::Command(C::JumpToNewLine)),
            (EDIT, 14, Msg::Command(C::ToggleCase)),
            (EDIT, 16, Msg::Command(C::MoveLinesUp)),
            (EDIT, 17, Msg::Command(C::MoveLinesDown)),
            (VIEW, 0, Msg::GitBlameToggle),
            (HELP, 0, Msg::ShowHelp(HelpPage::Readme)),
            (HELP, 1, Msg::ShowHelp(HelpPage::Changelog)),
            (HELP, 2, Msg::ShowHelp(HelpPage::License)),
            (HELP, 3, Msg::ShowHelp(HelpPage::ThirdPartyLicenses)),
            (HELP, 4, Msg::ShowAbout),
        ];
        for (menu, item, expected) in cases {
            assert_eq!(choose(menu, item), [expected], "menu {menu} item {item}");
        }
        // The table covers every enabled item exactly once.
        let enabled: usize = main_menu()
            .iter()
            .map(|m| m.items().iter().filter(|i| i.is_enabled()).count())
            .sum();
        assert_eq!(enabled, 23);
    }

    #[test]
    fn separators_are_not_enabled_items() {
        for menu in main_menu() {
            for item in menu.items() {
                assert_eq!(item.is_separator(), !item.is_enabled());
            }
        }
    }
}
