//! The `arena` program. What it does when it is launched, in order, each step behind one
//! contract of the `arena` library:
//!
//! 1. read the config file (`ArenaConfig`): `arena.toml`, or the file named as the argument;
//! 2. find the opening file named there; when it is missing, download the book again
//!    (`ensure_book`);
//! 3. read the openings (`OpeningReader`);
//! 4. make the engines named on the command line (`EngineRegistry`): not written yet;
//! 5. play the games (the `Engine` trait): not written yet;
//! 6. save every game (`Store`): not written yet.

use std::fs;
use std::process::ExitCode;

use arena::book::ensure_book;
use arena::config::ArenaConfig;
use arena::openings::{BOOK_URL, Opening, OpeningReader};
use arena::pgn::PgnReader;

/// The config file read when none is named.
const DEFAULT_CONFIG: &str = "arena.toml";

/// Runs the launch steps that exist. What went wrong is printed on stderr, with exit code 1.
fn main() -> ExitCode {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_CONFIG.to_string());
    match launch(&path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("arena: {problem}");
            ExitCode::FAILURE
        }
    }
}

/// Reads the config file at `path`, makes sure the opening book is there and reads it. The error
/// is the text to show.
fn launch(path: &str) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let config = ArenaConfig::from_toml(&text).map_err(|error| error.to_string())?;
    println!(
        "config: {path} ({} engines, {} match types, {} games at a time)",
        config.engine_names().len(),
        config.match_type_names().len(),
        config.parallel_games()
    );

    let openings = read_openings(&config, &PgnReader::new())?;
    println!("openings: {}", openings.len());
    println!("matches cannot be played yet");
    Ok(())
}

/// The openings of the config's opening file, read with `reader`. The book is downloaded first
/// when the file is missing. The error is the text to show.
fn read_openings(config: &ArenaConfig, reader: &dyn OpeningReader) -> Result<Vec<Opening>, String> {
    let file = config.opening_file();
    if ensure_book(file, BOOK_URL).map_err(|error| error.to_string())? {
        println!("opening book: downloaded to {}", file.display());
    }
    let text = fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    reader.read(&text).map_err(|error| error.to_string())
}
