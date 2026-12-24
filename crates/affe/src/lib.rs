//! affe - a full-fledged editor.
//!
//! The library holds everything; `main.rs` is the command line around it. The split exists so
//! that the benchmarks (`benches/`) can use the same code as the application.
//!
//! Affe was ported from a Python implementation that no longer lives in the working tree. Comments
//! that name a Python source such as `149165e:src/util/text_helper.py` mean the file at git commit
//! `149165e` (the last Python commit): `git show 149165e:src/util/text_helper.py`.

pub mod animation;
pub mod app;
pub mod background;
pub mod cli;
pub mod clipboard;
pub mod completion;
pub mod dialogs;
pub mod editor;
pub mod eggs;
pub mod file;
pub mod find;
pub mod first_frame;
pub mod git;
pub mod highlight;
pub mod menu;
pub mod prompt;
pub mod theme;
pub mod ui;
pub mod update;

#[cfg(test)]
mod testutil;
