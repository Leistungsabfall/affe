//! The easter eggs: "Mind = Blown" ([`mind_blown`]), the paint app ([`paint`]) and the chess game,
//! whose engine is a port of Thomas Ahle's `sunfish` ([`sunfish`], run on its own thread by
//! [`engine_thread`]).

pub mod chess;
pub mod engine_thread;
pub mod mind_blown;
mod mind_blown_frames;
pub mod paint;
pub mod sunfish;
