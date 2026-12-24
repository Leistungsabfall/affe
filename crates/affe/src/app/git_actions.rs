//! The two git actions of the application: git blame mode (Ctrl+B, View > git blame, and Esc as
//! the third step of the exit chain) and "Restore from git" (Ctrl+G, File > Restore from git).
//! The Python originals are `handle_toggle_git_blame` and `handle_git_revert` of
//! `149165e:src/handlers/actions.py`.
//!
//! # Blame mode
//!
//! [`AffeApp::toggle_git_blame`] flips the mode in the editor (which tells the worker; see
//! [`crate::git::blame`]) and updates the `[*]`/`[ ]` of the menu item. On an untracked file the
//! mode stays off and the "Error getting git blame info" dialog opens instead. "Untracked" is
//! what the git task found out last (Python asked `git` again, on the UI thread); until the first
//! report, in the first moments after start, every file counts as untracked.
//!
//! # Restore
//!
//! ```text
//!  Ctrl+G ─ untracked? ─ yes ─► dialog "Error restoring file from git" [Close]
//!             │ no
//!             ▼
//!  dialog "Restore from git" [Cancel] [Perform git checkout]
//!             │ Perform (the dialog closes)
//!             ▼
//!  thread: git checkout -- <relative path>  (in the git dir)  ──► AppEvent::GitRevertResult(ok)
//!             ▼ UI thread
//!   ok:     read the file, replace the text (one undo step), saved text = the file, cursor row/col kept
//!   failed: dialog "Error performing git checkout" [Close]
//! ```
//!
//! Python ran `git checkout` in the button handler, on the UI thread, and showed the failure from
//! the next tick of the background worker. Here the subprocess runs on a short-lived thread (a
//! slow repository must not freeze the editor), and the failure is shown when its result arrives
//! (or, if another dialog is open then, as soon as that is closed: dialogs are never stacked).
//! Without an event loop (the tests) the checkout runs at once.
//!
//! A read-only buffer is restored like any other (`TextArea.text = …` bypasses the read-only
//! flag in Python, and so does [`EditorView::reload`](crate::editor::EditorView::reload)).

use igel::widgets::open_message_dialog;

use super::{AffeApp, AppEvent, Msg};
use crate::git::cmd::{GitRunner, SystemGit, arg};
use crate::git::{GIT_ERROR_TEXT, repo};
use crate::menu;

impl AffeApp {
    /// Ctrl+B, the View menu item and the Esc chain (`handle_toggle_git_blame`).
    pub(super) fn toggle_git_blame(&mut self) {
        if self.editor().git().untracked() {
            self.set_git_blame_active(false);
            open_message_dialog::<Msg>(
                &mut self.ui,
                "Error getting git blame info",
                GIT_ERROR_TEXT,
                &[("Close", None)],
            );
            return;
        }
        let active = !self.editor().blame_active();
        self.set_git_blame_active(active);
    }

    /// Ctrl+G and the File menu item (`handle_git_revert`): the confirmation, or the error that
    /// the file is not tracked.
    pub(super) fn show_restore_dialog(&mut self) {
        if self.revert_running {
            return; // one checkout at a time
        }
        if self.editor().git().untracked() {
            open_message_dialog::<Msg>(
                &mut self.ui,
                "Error restoring file from git",
                GIT_ERROR_TEXT,
                &[("Close", None)],
            );
            return;
        }
        open_message_dialog(
            &mut self.ui,
            "Restore from git",
            "Resets this file to the version stored in git (git checkout -- <file>).\n\
             Current changes will get lost.",
            &[
                ("Cancel", None),
                ("Perform git checkout", Some(Msg::GitRevertConfirm)),
            ],
        );
    }

    /// "Perform git checkout": runs `git checkout -- <relative path>` in the git directory off the
    /// UI thread. The result comes back as [`AppEvent::GitRevertResult`].
    pub(super) fn perform_git_revert(&mut self) {
        if self.revert_running {
            return;
        }
        let path = self.editor().path().to_path_buf();
        let location = repo::real_path(&path).and_then(|real| {
            let git_dir = repo::find_git_dir(&real)?;
            let relative = repo::relative_path(&real, &git_dir);
            Some((git_dir, relative))
        });
        let Some((git_dir, relative)) = location else {
            self.git_revert_result(false); // no repository: as if `git` had failed
            return;
        };
        let checkout = move || {
            let args = [arg("checkout"), arg("--"), relative.as_os_str()];
            SystemGit.run(&git_dir, &args).0 == 0
        };
        match self.handle.clone() {
            Some(handle) => {
                self.revert_running = true;
                let spawned = std::thread::Builder::new()
                    .name("git-revert".to_owned())
                    .spawn(move || {
                        let ok = checkout();
                        let _ = handle.post_user_event(AppEvent::GitRevertResult(ok));
                    });
                if spawned.is_err() {
                    self.git_revert_result(false);
                }
            }
            None => {
                let ok = checkout();
                self.git_revert_result(ok);
            }
        }
    }

    /// The checkout finished. Returns whether the screen changed.
    ///
    /// On success the file is read again and the text replaced (the cursor keeps its row and
    /// column, the text counts as saved); on failure the error dialog opens (see
    /// [`AffeApp::show_pending_dialogs`]).
    pub(super) fn git_revert_result(&mut self, ok: bool) -> bool {
        self.revert_running = false;
        if !ok {
            self.revert_failed = true;
            self.show_pending_dialogs();
            return true;
        }
        if let Some(text) = self.reread_file() {
            self.editor_mut().reload(&text);
        }
        true
    }

    /// Opens the dialogs that were waiting for another dialog to close: the error of a failed
    /// checkout (`check_for_git_revert_result`: title and text as in Python).
    pub(super) fn show_pending_dialogs(&mut self) {
        if self.revert_failed && !self.ui.has_modal() {
            self.revert_failed = false;
            open_message_dialog::<Msg>(
                &mut self.ui,
                "Error performing git checkout",
                &format!("Restoring failed. {GIT_ERROR_TEXT}"),
                &[("Close", None)],
            );
        }
    }

    /// Sets blame mode and the `[*]`/`[ ]` of the View menu item (Requirement 34.3).
    pub fn set_git_blame_active(&mut self, active: bool) {
        self.editor_mut().set_blame_active(active);
        let (menu_index, item) = menu::GIT_BLAME_ITEM;
        self.menu
            .set_item_label(menu_index, item, &menu::git_blame_label(active));
    }

    /// The label of the View menu's git blame item (for tests).
    #[cfg(test)]
    pub fn menu_label_for_test(&self) -> String {
        let (menu_index, item) = menu::GIT_BLAME_ITEM;
        self.menu
            .item_label(menu_index, item)
            .expect("the git blame item exists")
    }

    /// Whether a checkout is running on its thread (for tests).
    #[cfg(test)]
    pub fn revert_running_for_test(&self) -> bool {
        self.revert_running
    }
}
