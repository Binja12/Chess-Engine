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
//! - [`store::Store`]: saves played games and gives them back;
//! - [`game::play_game`]: plays one game between two engines and hands it to the store.
//! - [`sqlite_store::SqliteStore`]: the `Store` that keeps games in a SQLite database file.
//! - [`uci_player::UciPlayer`]: an outside UCI program (Stockfish, our `uci` binary) as a player.
//!
//! The engines themselves are behind `engine_api::Engine`, which already exists.
//!
//! `EngineRegistry` has no implementation yet, so the `arena` program plays no game yet.

pub mod book;
pub mod config;
pub mod engines;
pub mod game;
pub mod openings;
pub mod pgn;
mod rng;
pub mod sqlite_store;
pub mod store;
pub mod uci_player;
