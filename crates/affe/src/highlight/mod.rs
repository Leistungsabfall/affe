//! Syntax highlighting: the embedded syntax and theme sets ([`assets`]), the ordered syntax
//! selection ([`mapping`]), the conversion of syntect styles to igel styles ([`theme`]) and the
//! one-shot whole-file highlighting of `--print` ([`mod@print`]) and of the help dialogs ([`oneshot`]).
//!
//! The live, incremental highlighter of the editor builds on these pieces: [`engine`] (the pure
//! incremental highlighter: checkpoints, early stop, approximation), [`spans`] (compact span
//! storage with interned styles), [`worker`] (the thread, its protocol and priorities),
//! [`detect`] (when to re-detect the syntax).

pub mod assets;
pub mod detect;
pub mod engine;
pub mod mapping;
pub mod oneshot;
pub mod print;
pub mod spans;
pub mod theme;
pub mod worker;

#[cfg(test)]
mod tests;
