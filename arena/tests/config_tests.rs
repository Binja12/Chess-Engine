//! # The config file (arena)
//!
//! **What is tested.** `ArenaConfig::from_toml`: the text of a config file goes in, and the
//! settings come back through the getters, or an error says what is wrong.
//! - a full file gives every setting; engine names, match type names and option names come back in
//!   alphabetical order; a name that is not in the file gives nothing;
//! - `[arena]` and `[openings]` are required with all their fields; the `engines` and `match_types`
//!   tables may be left out;
//! - `parallel_games` goes from 1 up to the number of logical processors of this machine;
//! - `storage`, `rating` and the opening `file` are not empty;
//! - every engine is a UCI program: `program` is required and not empty, `args` and `options` may
//!   be left out; an option is on/off, a whole number or text; `builtin` is not a setting;
//! - a match type: the number of games, where the games start, the time, the increment, the seed;
//! - an unknown key anywhere is an error;
//! - text that is not TOML, or a value of the wrong type, is an error;
//! - every error starts with `config: `, names the setting that is wrong, and names the engine or
//!   the match type the problem is in;
//! - the file system is not looked at.
//!
//! Run only these tests with `cargo test -p arena --test config_tests`.

use arena::config::{ArenaConfig, OpeningSource, OptionSetting};
use std::path::Path;
use std::time::Duration;

/// The two required tables, with valid values. Tests add engines and match types after it.
const REQUIRED: &str = r#"[arena]
parallel_games = 1
storage = "results"
rating = "elo"

[openings]
file = "openings/8moves_v3.pgn"
"#;

/// A file with every kind of setting: one of our own engines written as a program with an
/// argument, a UCI program with an argument and one option of each kind, a match type from the book and a match type from the start position.
const FULL: &str = r#"[arena]
parallel_games = 1
storage = "results"
rating = "elo"

[openings]
file = "openings/8moves_v3.pgn"

[engines.ab]
program = "target/release/uci.exe"
args = ["ab"]

[engines.stockfish1320]
program = "engines/stockfish.exe"
args = ["--some-arg"]
options = { UCI_LimitStrength = true, UCI_Elo = 1320, SyzygyPath = "tables" }

[match_types.heu]
games = 6
openings = "book"
time_seconds = 120
increment_seconds = 1
seed = 7

[match_types.1v1]
games = 1
openings = "start"
time_seconds = 0.5
"#;

/// The text of a config file: the required tables followed by `rest`.
fn with(rest: &str) -> String {
    format!("{REQUIRED}\n{rest}")
}

/// The text of a config file with the given `[arena]` and `[openings]` tables and nothing else.
fn tables(arena: &str, openings: &str) -> String {
    format!("{arena}\n{openings}\n")
}

/// A valid `[arena]` table.
const ARENA: &str = "[arena]\nparallel_games = 1\nstorage = \"results\"\nrating = \"elo\"\n";

/// A valid `[openings]` table.
const OPENINGS: &str = "[openings]\nfile = \"openings/8moves_v3.pgn\"\n";

/// The settings of `text`, which must be a valid config file.
fn read(text: &str) -> ArenaConfig {
    match ArenaConfig::from_toml(text) {
        Ok(config) => config,
        Err(error) => panic!("this file must be accepted, but: {error}\n{text}"),
    }
}

/// The error text of `text`, which must not be accepted. Every error starts with `config: `.
fn error_of(text: &str) -> String {
    let error = match ArenaConfig::from_toml(text) {
        Ok(_) => panic!("this file must be an error:\n{text}"),
        Err(error) => error.to_string(),
    };
    assert!(
        error.starts_with("config: "),
        "the error must start with `config: `: {error}"
    );
    error
}

/// Checks that `text` is an error whose text has every one of `names`.
fn assert_error_names(text: &str, names: &[&str]) {
    let error = error_of(text);
    for name in names {
        assert!(
            error.contains(name),
            "the error must name `{name}`: {error}"
        );
    }
}

/// Checks that `text` is an error whose text has every one of `names` and at least one of
/// `one_of`.
fn assert_error_names_one_of(text: &str, names: &[&str], one_of: &[&str]) {
    let error = error_of(text);
    for name in names {
        assert!(
            error.contains(name),
            "the error must name `{name}`: {error}"
        );
    }
    assert!(
        one_of.iter().any(|name| error.contains(name)),
        "the error must name one of {one_of:?}: {error}"
    );
}

/// How many logical processors this machine has.
fn processors() -> usize {
    std::thread::available_parallelism()
        .expect("the machine must say how many processors it has")
        .get()
}

/// The text of a config file with `parallel_games = value` and everything else valid.
fn with_parallel_games(value: &str) -> String {
    tables(
        &format!("[arena]\nparallel_games = {value}\nstorage = \"results\"\nrating = \"elo\"\n"),
        OPENINGS,
    )
}

/// The text of a config file with one match type called `quick` that has the given lines.
fn with_match_type(lines: &str) -> String {
    with(&format!("[match_types.quick]\n{lines}\n"))
}

/// The text of a config file with one engine called `sf` that has the given lines.
fn with_engine(lines: &str) -> String {
    with(&format!("[engines.sf]\n{lines}\n"))
}

// ---------------------------------------------------------------------------------------------
// A full file
// ---------------------------------------------------------------------------------------------

// 1. The [arena] and [openings] settings of a full file.
#[test]
fn full_file_gives_the_arena_and_opening_settings() {
    let config = read(FULL);
    assert_eq!(config.parallel_games(), 1);
    assert_eq!(config.storage(), "results");
    assert_eq!(config.rating(), "elo");
    assert_eq!(config.opening_file(), Path::new("openings/8moves_v3.pgn"));
}

// 2. The engine names of a full file, in alphabetical order.
#[test]
fn full_file_gives_the_engine_names_in_alphabetical_order() {
    let config = read(FULL);
    assert_eq!(config.engine_names(), vec!["ab", "stockfish1320"]);
}

// 3. One of our own engines of a full file: its program, its argument, and no options.
#[test]
fn full_file_gives_our_own_engine_as_a_program() {
    let config = read(FULL);
    let engine = config.engine("ab").expect("the engine `ab` is in the file");
    assert_eq!(engine.program(), Path::new("target/release/uci.exe"));
    assert_eq!(engine.args(), ["ab".to_string()]);
    assert!(engine.options().is_empty());
}

// 4. Another UCI program of a full file: its program, its arguments, and its options in alphabetical
//    order of their names, each with its kind of value.
#[test]
fn full_file_gives_the_program_engine_with_arguments_and_options() {
    let config = read(FULL);
    let engine = config
        .engine("stockfish1320")
        .expect("the engine `stockfish1320` is in the file");
    assert_eq!(engine.program(), Path::new("engines/stockfish.exe"));
    assert_eq!(engine.args(), ["--some-arg".to_string()]);
    assert_eq!(
        engine.options(),
        [
            (
                "SyzygyPath".to_string(),
                OptionSetting::Text("tables".to_string())
            ),
            ("UCI_Elo".to_string(), OptionSetting::Spin(1320)),
            ("UCI_LimitStrength".to_string(), OptionSetting::Check(true)),
        ]
    );
}

// 5. The match type names of a full file, in alphabetical order.
#[test]
fn full_file_gives_the_match_type_names_in_alphabetical_order() {
    let config = read(FULL);
    assert_eq!(config.match_type_names(), vec!["1v1", "heu"]);
}

// 6. A match type from the book, with an increment and a seed.
#[test]
fn full_file_gives_the_book_match_type() {
    let config = read(FULL);
    let test = config
        .match_type("heu")
        .expect("the match type `heu` is in the file");
    assert_eq!(test.games(), 6);
    assert_eq!(test.openings(), OpeningSource::Book);
    assert_eq!(test.time(), Duration::from_secs(120));
    assert_eq!(test.increment(), Duration::from_secs(1));
    assert_eq!(test.seed(), Some(7));
}

// 7. A match type from the start position, with half a second, no increment and no seed.
#[test]
fn full_file_gives_the_start_match_type() {
    let config = read(FULL);
    let test = config
        .match_type("1v1")
        .expect("the match type `1v1` is in the file");
    assert_eq!(test.games(), 1);
    assert_eq!(test.openings(), OpeningSource::Start);
    assert_eq!(test.time(), Duration::from_millis(500));
    assert_eq!(test.increment(), Duration::ZERO);
    assert_eq!(test.seed(), None);
}

// 8. A name that is not in the file gives no engine and no match type.
#[test]
fn a_name_that_is_not_in_the_file_gives_nothing() {
    let config = read(FULL);
    assert!(config.engine("nobody").is_none());
    assert!(config.match_type("nothing").is_none());
    // An engine's name is not a match type's name, and the other way round.
    assert!(config.engine("heu").is_none());
    assert!(config.match_type("ab").is_none());
}

// 9. Engines and match types come back in alphabetical order, whatever their order in the file.
#[test]
fn names_are_alphabetical_whatever_the_order_in_the_file() {
    let config = read(&with(
        r#"[engines.zeta]
program = "engines/zeta.exe"

[engines.alpha]
program = "engines/alpha.exe"

[engines.mid]
program = "engines/mid.exe"

[match_types.slow]
games = 2
openings = "book"
time_seconds = 60

[match_types.fast]
games = 2
openings = "book"
time_seconds = 1
"#,
    ));
    assert_eq!(config.engine_names(), vec!["alpha", "mid", "zeta"]);
    assert_eq!(config.match_type_names(), vec!["fast", "slow"]);
}

// ---------------------------------------------------------------------------------------------
// Required and optional tables
// ---------------------------------------------------------------------------------------------

// 10. Without the engines and match_types tables there are no engines and no match types.
#[test]
fn a_file_without_engines_and_match_types_has_none() {
    let config = read(REQUIRED);
    assert_eq!(config.parallel_games(), 1);
    assert_eq!(config.storage(), "results");
    assert_eq!(config.rating(), "elo");
    assert_eq!(config.opening_file(), Path::new("openings/8moves_v3.pgn"));
    assert!(config.engine_names().is_empty());
    assert!(config.match_type_names().is_empty());
}

// 11. A file without [arena] is an error.
#[test]
fn a_file_without_the_arena_table_is_an_error() {
    assert_error_names(OPENINGS, &["arena"]);
}

// 12. A file without [openings] is an error.
#[test]
fn a_file_without_the_openings_table_is_an_error() {
    assert_error_names(ARENA, &["openings"]);
}

// 13. Empty text is an error: the required tables are missing.
#[test]
fn empty_text_is_an_error() {
    error_of("");
}

// 14. [arena] without parallel_games is an error.
#[test]
fn arena_without_parallel_games_is_an_error() {
    let text = tables(
        "[arena]\nstorage = \"results\"\nrating = \"elo\"\n",
        OPENINGS,
    );
    assert_error_names(&text, &["parallel_games"]);
}

// 15. [arena] without storage is an error.
#[test]
fn arena_without_storage_is_an_error() {
    let text = tables("[arena]\nparallel_games = 1\nrating = \"elo\"\n", OPENINGS);
    assert_error_names(&text, &["storage"]);
}

// 16. [arena] without rating is an error.
#[test]
fn arena_without_rating_is_an_error() {
    let text = tables(
        "[arena]\nparallel_games = 1\nstorage = \"results\"\n",
        OPENINGS,
    );
    assert_error_names(&text, &["rating"]);
}

// 17. [openings] without file is an error.
#[test]
fn openings_without_file_is_an_error() {
    let text = tables(ARENA, "[openings]\n");
    assert_error_names(&text, &["file"]);
}

// ---------------------------------------------------------------------------------------------
// parallel_games
// ---------------------------------------------------------------------------------------------

// 18. One game at a time is allowed.
#[test]
fn parallel_games_of_one_is_allowed() {
    assert_eq!(read(&with_parallel_games("1")).parallel_games(), 1);
}

// 19. As many games as the machine has logical processors is allowed.
#[test]
fn parallel_games_equal_to_the_processors_of_the_machine_is_allowed() {
    let most = processors();
    let config = read(&with_parallel_games(&most.to_string()));
    assert_eq!(config.parallel_games(), most);
}

// 20. One more game than the machine has logical processors is an error.
#[test]
fn parallel_games_above_the_processors_of_the_machine_is_an_error() {
    let too_many = processors() + 1;
    assert_error_names(
        &with_parallel_games(&too_many.to_string()),
        &["parallel_games"],
    );
}

// 21. No games at a time is an error.
#[test]
fn parallel_games_of_zero_is_an_error() {
    assert_error_names(&with_parallel_games("0"), &["parallel_games"]);
}

// 22. A negative number of games at a time is an error.
#[test]
fn negative_parallel_games_is_an_error() {
    assert_error_names(&with_parallel_games("-1"), &["parallel_games"]);
}

// ---------------------------------------------------------------------------------------------
// Text that must not be empty
// ---------------------------------------------------------------------------------------------

// 23. An empty storage is an error.
#[test]
fn empty_storage_is_an_error() {
    let text = tables(
        "[arena]\nparallel_games = 1\nstorage = \"\"\nrating = \"elo\"\n",
        OPENINGS,
    );
    assert_error_names(&text, &["storage"]);
}

// 24. An empty rating is an error.
#[test]
fn empty_rating_is_an_error() {
    let text = tables(
        "[arena]\nparallel_games = 1\nstorage = \"results\"\nrating = \"\"\n",
        OPENINGS,
    );
    assert_error_names(&text, &["rating"]);
}

// 25. An empty opening file is an error.
#[test]
fn empty_opening_file_is_an_error() {
    let text = tables(ARENA, "[openings]\nfile = \"\"\n");
    assert_error_names(&text, &["file"]);
}

// ---------------------------------------------------------------------------------------------
// Engines
// ---------------------------------------------------------------------------------------------

// 26. A program without arguments and options has none.
#[test]
fn a_program_without_args_and_options_has_none() {
    let config = read(&with_engine("program = \"engines/sf.exe\""));
    let engine = config.engine("sf").expect("the engine `sf` is in the file");
    assert_eq!(engine.program(), Path::new("engines/sf.exe"));
    assert!(engine.args().is_empty());
    assert!(engine.options().is_empty());
}

// 27. The arguments of a program come back in the order of the file.
#[test]
fn the_args_of_a_program_keep_their_order() {
    let config = read(&with_engine(
        "program = \"engines/sf.exe\"\nargs = [\"zz\", \"aa\", \"mm\"]",
    ));
    let engine = config.engine("sf").expect("the engine `sf` is in the file");
    assert_eq!(
        engine.args(),
        ["zz".to_string(), "aa".to_string(), "mm".to_string()]
    );
}

// 28. An empty list of arguments and an empty options table are allowed.
#[test]
fn empty_args_and_options_are_allowed() {
    let config = read(&with_engine(
        "program = \"engines/sf.exe\"\nargs = []\noptions = {}",
    ));
    let engine = config.engine("sf").expect("the engine `sf` is in the file");
    assert!(engine.args().is_empty());
    assert!(engine.options().is_empty());
}

// 29. Each kind of option value: true and false are on/off, a whole number (also zero and a
//     negative one) is a number, text (also empty text) is text. The options come back in
//     alphabetical order of their names.
#[test]
fn every_kind_of_option_value_is_read() {
    let config = read(&with_engine(
        "program = \"engines/sf.exe\"\noptions = { ponder = false, hash = 64, contempt = -20, \
         analyse = true, book = \"\", threads = 0, variant = \"chess\" }",
    ));
    let engine = config.engine("sf").expect("the engine `sf` is in the file");
    assert_eq!(
        engine.options(),
        [
            ("analyse".to_string(), OptionSetting::Check(true)),
            ("book".to_string(), OptionSetting::Text(String::new())),
            ("contempt".to_string(), OptionSetting::Spin(-20)),
            ("hash".to_string(), OptionSetting::Spin(64)),
            ("ponder".to_string(), OptionSetting::Check(false)),
            ("threads".to_string(), OptionSetting::Spin(0)),
            (
                "variant".to_string(),
                OptionSetting::Text("chess".to_string())
            ),
        ]
    );
}

// 30. An engine without program is an error, with no settings at all and with other settings.
#[test]
fn an_engine_without_program_is_an_error() {
    assert_error_names(&with("[engines.sf]\n"), &["sf", "program"]);
    assert_error_names(
        &with_engine("args = [\"ab\"]\noptions = { hash = 64 }"),
        &["sf", "program"],
    );
}

// 31. `builtin` is not a setting of an engine: an engine that has it is an error, alone and next
//     to a program.
#[test]
fn builtin_in_an_engine_is_an_error() {
    assert_error_names(&with_engine("builtin = \"ab\""), &["sf", "builtin"]);
    assert_error_names(
        &with_engine("program = \"engines/sf.exe\"\nbuiltin = \"ab\""),
        &["sf", "builtin"],
    );
}

// 32. An empty program is an error.
#[test]
fn an_empty_program_is_an_error() {
    assert_error_names(&with_engine("program = \"\""), &["sf", "program"]);
}

// 33. An option with a fractional number is an error.
#[test]
fn an_option_with_a_fractional_number_is_an_error() {
    assert_error_names_one_of(
        &with_engine("program = \"engines/sf.exe\"\noptions = { slack = 1.5 }"),
        &["sf"],
        &["options", "slack"],
    );
}

// 34. An option with a list is an error.
#[test]
fn an_option_with_a_list_is_an_error() {
    assert_error_names_one_of(
        &with_engine("program = \"engines/sf.exe\"\noptions = { paths = [\"a\", \"b\"] }"),
        &["sf"],
        &["options", "paths"],
    );
}

// 35. The error of a wrong engine names that engine, not a valid one next to it.
#[test]
fn the_error_names_the_engine_that_is_wrong() {
    let text = with(
        "[engines.good]\nprogram = \"engines/ab.exe\"\n\n[engines.broken]\nprogram = \"\"\n\n\
         [engines.fine]\nprogram = \"engines/sf.exe\"\n",
    );
    let error = error_of(&text);
    assert!(
        error.contains("broken"),
        "the error must name `broken`: {error}"
    );
    assert!(
        !error.contains("good"),
        "the error must not name `good`: {error}"
    );
    assert!(
        !error.contains("fine"),
        "the error must not name `fine`: {error}"
    );
}

// ---------------------------------------------------------------------------------------------
// Match types
// ---------------------------------------------------------------------------------------------

// 36. A match type from the book with an even number of games is allowed.
#[test]
fn a_book_match_type_with_an_even_number_of_games_is_allowed() {
    let config = read(&with_match_type(
        "games = 200\nopenings = \"book\"\ntime_seconds = 10",
    ));
    let test = config
        .match_type("quick")
        .expect("the match type `quick` is in the file");
    assert_eq!(test.games(), 200);
    assert_eq!(test.openings(), OpeningSource::Book);
}

// 37. A match type from the book with an odd number of games is an error: each opening is played
//     with both colors.
#[test]
fn a_book_match_type_with_an_odd_number_of_games_is_an_error() {
    assert_error_names(
        &with_match_type("games = 5\nopenings = \"book\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
    assert_error_names(
        &with_match_type("games = 1\nopenings = \"book\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
}

// 38. A match type from the start position may have an odd or an even number of games.
#[test]
fn a_start_match_type_may_have_any_number_of_games_from_one() {
    for games in [1, 2, 3, 10, 101] {
        let config = read(&with_match_type(&format!(
            "games = {games}\nopenings = \"start\"\ntime_seconds = 10"
        )));
        let test = config
            .match_type("quick")
            .expect("the match type `quick` is in the file");
        assert_eq!(test.games(), games);
        assert_eq!(test.openings(), OpeningSource::Start);
    }
}

// 39. No games is an error, from the book and from the start position.
#[test]
fn a_match_type_with_zero_games_is_an_error() {
    assert_error_names(
        &with_match_type("games = 0\nopenings = \"book\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
    assert_error_names(
        &with_match_type("games = 0\nopenings = \"start\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
}

// 40. A negative number of games is an error.
#[test]
fn a_match_type_with_negative_games_is_an_error() {
    assert_error_names(
        &with_match_type("games = -2\nopenings = \"start\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
}

// 41. A match type without games is an error.
#[test]
fn a_match_type_without_games_is_an_error() {
    assert_error_names(
        &with_match_type("openings = \"start\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
}

// 42. An openings value that is not "book" or "start" is an error.
#[test]
fn a_match_type_with_unknown_openings_is_an_error() {
    for value in ["\"random\"", "\"\"", "\"Book\"", "\"START\""] {
        assert_error_names(
            &with_match_type(&format!("games = 2\nopenings = {value}\ntime_seconds = 10")),
            &["quick", "openings"],
        );
    }
}

// 43. The time is a whole or a fractional number of seconds.
#[test]
fn the_time_is_whole_or_fractional_seconds() {
    let cases = [
        ("120", Duration::from_secs(120)),
        ("1", Duration::from_secs(1)),
        ("0.5", Duration::from_millis(500)),
        ("2.25", Duration::from_millis(2250)),
        ("10.0", Duration::from_secs(10)),
    ];
    for (value, expected) in cases {
        let config = read(&with_match_type(&format!(
            "games = 2\nopenings = \"start\"\ntime_seconds = {value}"
        )));
        let test = config
            .match_type("quick")
            .expect("the match type `quick` is in the file");
        assert_eq!(test.time(), expected, "time_seconds = {value}");
    }
}

// 44. A match type without a time is an error.
#[test]
fn a_match_type_without_time_is_an_error() {
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"start\""),
        &["quick", "time_seconds"],
    );
}

// 45. A time of zero is an error, written whole or fractional.
#[test]
fn a_time_of_zero_is_an_error() {
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"start\"\ntime_seconds = 0"),
        &["quick", "time_seconds"],
    );
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"start\"\ntime_seconds = 0.0"),
        &["quick", "time_seconds"],
    );
}

// 46. A negative time is an error, whole or fractional.
#[test]
fn a_negative_time_is_an_error() {
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"start\"\ntime_seconds = -5"),
        &["quick", "time_seconds"],
    );
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"start\"\ntime_seconds = -0.5"),
        &["quick", "time_seconds"],
    );
}

// 47. A missing increment means no increment.
#[test]
fn a_missing_increment_is_zero() {
    let config = read(&with_match_type(
        "games = 2\nopenings = \"start\"\ntime_seconds = 10",
    ));
    let test = config
        .match_type("quick")
        .expect("the match type `quick` is in the file");
    assert_eq!(test.increment(), Duration::ZERO);
}

// 48. The increment is zero or more, whole or fractional seconds.
#[test]
fn the_increment_is_zero_or_more_whole_or_fractional_seconds() {
    let cases = [
        ("0", Duration::ZERO),
        ("0.0", Duration::ZERO),
        ("1", Duration::from_secs(1)),
        ("0.25", Duration::from_millis(250)),
        ("2.5", Duration::from_millis(2500)),
    ];
    for (value, expected) in cases {
        let config = read(&with_match_type(&format!(
            "games = 2\nopenings = \"start\"\ntime_seconds = 10\nincrement_seconds = {value}"
        )));
        let test = config
            .match_type("quick")
            .expect("the match type `quick` is in the file");
        assert_eq!(test.increment(), expected, "increment_seconds = {value}");
        assert_eq!(test.time(), Duration::from_secs(10));
    }
}

// 49. A negative increment is an error, whole or fractional.
#[test]
fn a_negative_increment_is_an_error() {
    assert_error_names(
        &with_match_type(
            "games = 2\nopenings = \"start\"\ntime_seconds = 10\nincrement_seconds = -1",
        ),
        &["quick", "increment_seconds"],
    );
    assert_error_names(
        &with_match_type(
            "games = 2\nopenings = \"start\"\ntime_seconds = 10\nincrement_seconds = -0.1",
        ),
        &["quick", "increment_seconds"],
    );
}

// 50. A missing seed gives no seed.
#[test]
fn a_missing_seed_is_none() {
    let config = read(&with_match_type(
        "games = 2\nopenings = \"book\"\ntime_seconds = 10",
    ));
    let test = config
        .match_type("quick")
        .expect("the match type `quick` is in the file");
    assert_eq!(test.seed(), None);
}

// 51. A seed of zero is a seed, not a missing one; a large seed is kept as it is.
#[test]
fn a_seed_of_zero_or_more_is_kept() {
    for seed in [0u64, 1, 7, 9_000_000_000_000] {
        let config = read(&with_match_type(&format!(
            "games = 2\nopenings = \"book\"\ntime_seconds = 10\nseed = {seed}"
        )));
        let test = config
            .match_type("quick")
            .expect("the match type `quick` is in the file");
        assert_eq!(test.seed(), Some(seed));
    }
}

// 52. A negative seed is an error.
#[test]
fn a_negative_seed_is_an_error() {
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"book\"\ntime_seconds = 10\nseed = -1"),
        &["quick", "seed"],
    );
}

// 53. The error of a wrong match type names that match type, not a valid one next to it.
#[test]
fn the_error_names_the_match_type_that_is_wrong() {
    let text = with(
        "[match_types.good]\ngames = 2\nopenings = \"book\"\ntime_seconds = 10\n\n\
         [match_types.broken]\ngames = 0\nopenings = \"book\"\ntime_seconds = 10\n\n\
         [match_types.fine]\ngames = 1\nopenings = \"start\"\ntime_seconds = 10\n",
    );
    let error = error_of(&text);
    assert!(
        error.contains("broken"),
        "the error must name `broken`: {error}"
    );
    assert!(
        !error.contains("good"),
        "the error must not name `good`: {error}"
    );
    assert!(
        !error.contains("fine"),
        "the error must not name `fine`: {error}"
    );
}

// ---------------------------------------------------------------------------------------------
// Unknown keys
// ---------------------------------------------------------------------------------------------

// 54. An unknown key in [arena] is an error.
#[test]
fn an_unknown_key_in_arena_is_an_error() {
    let text = tables(
        "[arena]\nparallel_games = 1\nstorage = \"results\"\nrating = \"elo\"\nparalel_gamez = 2\n",
        OPENINGS,
    );
    assert_error_names(&text, &["paralel_gamez"]);
}

// 55. An unknown key in [openings] is an error.
#[test]
fn an_unknown_key_in_openings_is_an_error() {
    let text = tables(
        ARENA,
        "[openings]\nfile = \"openings/8moves_v3.pgn\"\nfolder = \"openings\"\n",
    );
    assert_error_names(&text, &["folder"]);
}

// 56. An unknown key in an engine is an error.
#[test]
fn an_unknown_key_in_an_engine_is_an_error() {
    assert_error_names(
        &with_engine("program = \"engines/sf.exe\"\ndepth_limit = 4"),
        &["sf", "depth_limit"],
    );
    assert_error_names(
        &with_engine("program = \"engines/sf.exe\"\narguments = [\"x\"]"),
        &["sf", "arguments"],
    );
}

// 57. An unknown key in a match type is an error.
#[test]
fn an_unknown_key_in_a_match_type_is_an_error() {
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"book\"\ntime_seconds = 10\ntime_secs = 3"),
        &["quick", "time_secs"],
    );
}

// 58. An unknown top-level table is an error.
#[test]
fn an_unknown_top_level_table_is_an_error() {
    assert_error_names(&with("[ratings]\nk_factor = 20\n"), &["ratings"]);
}

// 59. An unknown top-level key is an error.
#[test]
fn an_unknown_top_level_key_is_an_error() {
    let text = format!("verbose = true\n\n{REQUIRED}");
    assert_error_names(&text, &["verbose"]);
}

// ---------------------------------------------------------------------------------------------
// Not TOML, and values of the wrong type
// ---------------------------------------------------------------------------------------------

// 60. Text that is not TOML is an error.
#[test]
fn text_that_is_not_toml_is_an_error() {
    error_of("this is not a config file");
    error_of("[arena\nparallel_games = 1\n");
    error_of("[arena]\nparallel_games = \n");
    error_of("{ \"arena\": { \"parallel_games\": 1 } }");
}

// 61. parallel_games as text is an error.
#[test]
fn parallel_games_as_text_is_an_error() {
    assert_error_names(&with_parallel_games("\"two\""), &["parallel_games"]);
}

// 62. A fractional parallel_games is an error.
#[test]
fn fractional_parallel_games_is_an_error() {
    assert_error_names(&with_parallel_games("1.5"), &["parallel_games"]);
    assert_error_names(&with_parallel_games("1.0"), &["parallel_games"]);
}

// 63. storage, rating and file that are not text are an error.
#[test]
fn storage_rating_and_file_that_are_not_text_are_an_error() {
    assert_error_names(
        &tables(
            "[arena]\nparallel_games = 1\nstorage = 5\nrating = \"elo\"\n",
            OPENINGS,
        ),
        &["storage"],
    );
    assert_error_names(
        &tables(
            "[arena]\nparallel_games = 1\nstorage = \"results\"\nrating = true\n",
            OPENINGS,
        ),
        &["rating"],
    );
    assert_error_names(&tables(ARENA, "[openings]\nfile = 3\n"), &["file"]);
}

// 64. Engine settings of the wrong type are an error: a program that is not text,
//     args that are not a list of text, options that are not a table.
#[test]
fn engine_settings_of_the_wrong_type_are_an_error() {
    assert_error_names(&with_engine("program = false"), &["sf", "program"]);
    assert_error_names(&with_engine("program = 7"), &["sf", "program"]);
    assert_error_names(
        &with_engine("program = \"engines/sf.exe\"\nargs = \"--some-arg\""),
        &["sf", "args"],
    );
    assert_error_names(
        &with_engine("program = \"engines/sf.exe\"\nargs = [1, 2]"),
        &["sf", "args"],
    );
    assert_error_names(
        &with_engine("program = \"engines/sf.exe\"\noptions = \"hash=64\""),
        &["sf", "options"],
    );
}

// 65. Match type settings of the wrong type are an error: games as text or fractional, openings
//     that is not text, a time or an increment as text, a seed as text or fractional.
#[test]
fn match_type_settings_of_the_wrong_type_are_an_error() {
    assert_error_names(
        &with_match_type("games = \"many\"\nopenings = \"start\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
    assert_error_names(
        &with_match_type("games = 2.5\nopenings = \"start\"\ntime_seconds = 10"),
        &["quick", "games"],
    );
    assert_error_names(
        &with_match_type("games = 2\nopenings = 1\ntime_seconds = 10"),
        &["quick", "openings"],
    );
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"start\"\ntime_seconds = \"fast\""),
        &["quick", "time_seconds"],
    );
    assert_error_names(
        &with_match_type(
            "games = 2\nopenings = \"start\"\ntime_seconds = 10\nincrement_seconds = \"none\"",
        ),
        &["quick", "increment_seconds"],
    );
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"book\"\ntime_seconds = 10\nseed = \"lucky\""),
        &["quick", "seed"],
    );
    assert_error_names(
        &with_match_type("games = 2\nopenings = \"book\"\ntime_seconds = 10\nseed = 1.5"),
        &["quick", "seed"],
    );
}

// 66. engines and match_types that are not tables of tables are an error.
#[test]
fn engines_and_match_types_that_are_not_tables_are_an_error() {
    assert_error_names(&format!("engines = 3\n\n{REQUIRED}"), &["engines"]);
    assert_error_names(
        &format!("match_types = \"all\"\n\n{REQUIRED}"),
        &["match_types"],
    );
}

// ---------------------------------------------------------------------------------------------
// The file system
// ---------------------------------------------------------------------------------------------

// 67. A program and an opening file that do not exist are not an error: only the text is read.
#[test]
fn files_that_do_not_exist_are_not_an_error() {
    let text = format!(
        "{ARENA}\n[openings]\nfile = \"no/such/folder/no_such_book.pgn\"\n\n\
         [engines.ghost]\nprogram = \"no/such/folder/no_such_engine.exe\"\n"
    );
    let config = read(&text);
    assert_eq!(
        config.opening_file(),
        Path::new("no/such/folder/no_such_book.pgn")
    );
    let engine = config
        .engine("ghost")
        .expect("the engine `ghost` is in the file");
    assert_eq!(
        engine.program(),
        Path::new("no/such/folder/no_such_engine.exe")
    );
}

// 68. Reading the same text twice gives equal settings.
#[test]
fn the_same_text_gives_equal_settings() {
    assert_eq!(read(FULL), read(FULL));
}
