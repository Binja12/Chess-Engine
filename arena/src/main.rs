//! The `arena` program: plays one match, saves it and prints its totals.
//!
//! `arena [--config FILE] MATCH_TYPE ENGINE_A ENGINE_B`, for example `arena heu ab random`. The
//! match types and the engines are those of the config file (`arena.toml` when none is named).
//! The exit code is 0 for a match played to its end, 1 when something went wrong (printed on
//! stderr) and 2 for a wrong command line.

use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use arena::book::ensure_book;
use arena::config::{ArenaConfig, MatchTypeConfig, OpeningSource};
use arena::game::{SideTime, TimeControl};
use arena::matches::{MatchError, MatchSetup, Totals, new_seed, play_match};
use arena::openings::{BOOK_URL, Opening, OpeningReader, draw};
use arena::pgn::PgnReader;
use arena::sqlite_store::SqliteStore;
use arena::store::{MatchId, MatchInfo, Store};
use arena::uci_engines::UciEngines;
use board::position::{Position, START_FEN};

/// The config file read when none is named.
const DEFAULT_CONFIG: &str = "arena.toml";

/// The database file, inside the config's storage folder.
const DATABASE: &str = "games.db";

/// What is printed for a wrong command line.
const USAGE: &str = "usage: arena [--config FILE] MATCH_TYPE ENGINE_A ENGINE_B";

/// Plays the match the command line asks for.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (config_path, names) = match args[..] {
        ["--config", file, ref names @ ..] => (file, names),
        ref names => (DEFAULT_CONFIG, names),
    };
    let [match_type, engine_a, engine_b] = *names else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(config_path, match_type, engine_a, engine_b) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("arena: {problem}");
            ExitCode::FAILURE
        }
    }
}

/// Plays a match of the type `match_type` between two engines of the config file at `config_path`,
/// saves it and prints its totals. Everything that can be checked is checked before the
/// database is touched. The error is the text to show.
fn run(config_path: &str, match_type: &str, engine_a: &str, engine_b: &str) -> Result<(), String> {
    let text =
        fs::read_to_string(config_path).map_err(|error| format!("{config_path}: {error}"))?;
    let config = ArenaConfig::from_toml(&text).map_err(|error| error.to_string())?;
    let kind = config.match_type(match_type).ok_or_else(|| {
        let known = config.match_type_names().join(", ");
        format!("there is no match type `{match_type}` in {config_path} (there are: {known})")
    })?;
    for name in [engine_a, engine_b] {
        if config.engine(name).is_none() {
            let known = config.engine_names().join(", ");
            return Err(format!(
                "there is no engine `{name}` in {config_path} (there are: {known})"
            ));
        }
    }
    let engines = UciEngines::new(&config, kind.limits());

    let (openings, seed) = openings_for(&config, kind)?;
    let side = SideTime::new(kind.time(), kind.increment());
    let setup = MatchSetup::new(
        MatchInfo::new(match_type, engine_a, engine_b, kind.games(), seed),
        openings,
        Some(TimeControl::new(side, side, Duration::ZERO)),
        config.parallel_games(),
    );
    let mut store = SqliteStore::open(&Path::new(config.storage()).join(DATABASE))
        .map_err(|error| error.to_string())?;
    match play_match(&setup, &engines, &mut store) {
        Ok(id) => match print_match(&store, id)? {
            0 => Err(format!("match {id}: no game could start")),
            _ => Ok(()),
        },
        Err(error) => {
            // a stopped match has games to show too
            if let MatchError::Launches { id, .. } = &error {
                print_match(&store, *id)?;
            }
            Err(error.to_string())
        }
    }
}

/// Prints the match `id` as it is saved in `store`: its engines, how many of its games were
/// played, and its totals. Gives the number of games played.
fn print_match(store: &dyn Store, id: MatchId) -> Result<usize, String> {
    let info = store.match_info(id).map_err(|error| error.to_string())?;
    let games = store.match_games(id).map_err(|error| error.to_string())?;
    let totals = Totals::count(&info, &games);
    let (a, b) = (info.engine_a(), info.engine_b());
    println!("match {id}: {a} vs {b}");
    println!("games: {} of {}", games.len(), info.games());
    println!("seen from {}:", if a == b { "White" } else { a });
    println!(
        "wins {}, draws {}, losses {}, score {}",
        totals.wins(),
        totals.draws(),
        totals.losses(),
        totals.score()
    );
    Ok(games.len())
}

/// The openings of a match of the type `kind`, and the seed they were drawn with. A type that
/// starts in the start position has one opening without moves, and no seed. The error is the
/// text to show.
fn openings_for(
    config: &ArenaConfig,
    kind: &MatchTypeConfig,
) -> Result<(Vec<Opening>, Option<u64>), String> {
    match kind.openings() {
        OpeningSource::Start => {
            let start = Position::from_fen(START_FEN).expect("the start position is a valid FEN");
            Ok((vec![Opening::new(start, vec![])], None))
        }
        OpeningSource::Book => {
            let book = read_openings(config, &PgnReader::new())?;
            let seed = kind.seed().unwrap_or_else(new_seed);
            // each opening is played with both colors
            let count = kind.games() / 2;
            let drawn = draw(&book, count, seed).ok_or_else(|| {
                format!(
                    "{} has {} openings, the match needs {count}",
                    config.opening_file().display(),
                    book.len()
                )
            })?;
            Ok((drawn, Some(seed)))
        }
    }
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
