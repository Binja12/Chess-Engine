//! The arena: plays matches between engines and keeps the results.
//!
//! Each part of the arena is behind a contract, so a part can be written, tested and replaced
//! without touching the others:
//!
//! - [`config::ArenaConfig`]: the settings, read from the config file (`arena.toml`);
//! - [`openings::OpeningReader`]: turns the text of an opening file into openings
//!   ([`pgn::PgnReader`] reads PGN); [`openings::draw`] picks openings at random;
//! - [`book::ensure_book`]: downloads the opening book again when it is missing;
//! - [`engines::EngineRegistry`]: turns an engine's name into a player
//!   ([`uci_engines::UciEngines`] starts the programs of the config file);
//! - [`store::Store`]: saves matches and their games and gives them back;
//! - [`game::play_game`]: plays one game between two players;
//! - [`matches::play_match`]: plays a match, several games at a time, and saves it;
//! - [`sqlite_store::SqliteStore`]: the `Store` that keeps them in a SQLite database file;
//! - [`uci_player::UciPlayer`]: an outside UCI program (Stockfish, our `uci` binary) as a player.
//!
//! The engines themselves are behind `engine_api::Engine`, which already exists.

pub mod book;
pub mod config;
pub mod engines;
pub mod game;
pub mod matches;
pub mod openings;
pub mod pgn;
mod rng;
pub mod sqlite_store;
pub mod store;
pub mod uci_engines;
pub mod uci_player;
