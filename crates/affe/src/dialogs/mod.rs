//! The dialogs of the main menu: the About monkey ([`about`]), the help pages ([`help`]) and the
//! scrollable read-only dialog they share ([`scroll`]).
//!
//! The dialogs are built from igel widgets and opened as modal floats; the application keeps
//! the ids it needs (see [`crate::app`]). The unsaved-changes dialog and the other message dialogs
//! use igel's `open_message_dialog` directly.

pub mod about;
pub mod help;
pub mod scroll;

pub use help::HelpPage;
