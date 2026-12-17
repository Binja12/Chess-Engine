//! The arena: plays matches between engines and keeps the results.
//!
//! Each part of the arena is behind a contract, so a part can be written, tested and replaced
//! without touching the others:
//!
//! - [`config::ArenaConfig`]: the settings, read from the config file (`arena.toml`);
//! - [`openings::OpeningReader`]: turns the text of an opening file into openings
//!   ([`pgn::PgnReader`] reads PGN); [`openings::draw`] picks openings at random;
//! - [`book::ensure_book`]: downloads the opening book again when it is missing;
//! - [`engines::EngineRegistry`]: turns an engine's name into an engine that can play;
//! - [`store::Store`]: saves played games and gives them back.
//!
//! The engines themselves are behind `engine_api::Engine`, which already exists.
//!
//! `EngineRegistry` and `Store` have no implementations yet, and no game is played yet.

pub mod book;
pub mod config;
pub mod engines;
pub mod openings;
pub mod pgn;
mod rng;
pub mod store;
