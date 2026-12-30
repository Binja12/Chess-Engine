//! # The limits per move in the config file (arena, Jira B10)
//!
//! **What is tested.** The keys `depth`, `nodes` and `move_seconds`, which may be written in
//! `[engines.NAME]` and in `[match_types.NAME]`, and `limits()`, which gives them back.
//! - each key alone, all together, and none: a key that is left out is `None`, there is no
//!   default time;
//! - the smallest and largest values; seconds with a fraction and without;
//! - 0, a number below 0, a value of the wrong type and a depth that is too large are errors that
//!   name the setting (`engines.ab.depth`);
//! - the limits of one table do not touch another one;
//! - the project's own `arena.toml` is still accepted.
//!
//! Every test runs for both kinds of table.
//!
//! Run only these tests with `cargo test -p arena --test limits_config_tests`.

use std::fs;
use std::path::Path;
use std::time::Duration;

use arena::config::ArenaConfig;
use engine_api::SearchLimits;

/// No limit at all.
const NO_LIMITS: SearchLimits = SearchLimits {
    depth: None,
    nodes: None,
    time: None,
};

/// The two tables that can have limits.
#[derive(Clone, Copy, Debug)]
enum Table {
    /// `[engines.ab]`.
    Engine,
    /// `[match_types.heu]`.
    MatchType,
}

/// Both tables, for tests that hold for each of them.
const TABLES: [Table; 2] = [Table::Engine, Table::MatchType];

impl Table {
    /// The table's name in the file.
    fn name(self) -> &'static str {
        match self {
            Table::Engine => "engines.ab",
            Table::MatchType => "match_types.heu",
        }
    }

    /// The limits that `config` has for this table.
    fn limits(self, config: &ArenaConfig) -> SearchLimits {
        match self {
            Table::Engine => config.engine("ab").expect("the engine is there").limits(),
            Table::MatchType => config
                .match_type("heu")
                .expect("the match type is there")
                .limits(),
        }
    }

    /// A config file with `lines` added to this table.
    fn file(self, lines: &str) -> String {
        match self {
            Table::Engine => file(lines, ""),
            Table::MatchType => file("", lines),
        }
    }
}

/// A valid config file with one engine and one match type, with these lines added to them.
fn file(engine_lines: &str, match_type_lines: &str) -> String {
    format!(
        "[arena]\n\
         parallel_games = 1\n\
         storage = \"results\"\n\
         rating = \"elo\"\n\
         [openings]\n\
         file = \"book.pgn\"\n\
         [engines.ab]\n\
         program = \"uci\"\n\
         {engine_lines}\n\
         [match_types.heu]\n\
         games = 6\n\
         openings = \"book\"\n\
         time_seconds = 120\n\
         {match_type_lines}\n"
    )
}

/// The settings of `text`, which must be accepted.
fn read(text: &str) -> ArenaConfig {
    ArenaConfig::from_toml(text)
        .unwrap_or_else(|error| panic!("this file must be accepted, but: {error}\n{text}"))
}

/// Checks that `lines` give the limits `expected`, in both tables.
fn assert_limits(lines: &str, expected: SearchLimits) {
    for table in TABLES {
        let config = read(&table.file(lines));
        assert_eq!(table.limits(&config), expected, "{table:?} with `{lines}`");
    }
}

/// The error text of `key = value` in `table`, which must not be accepted.
fn error_of(table: Table, key: &str, value: &str) -> String {
    let text = table.file(&format!("{key} = {value}"));
    match ArenaConfig::from_toml(&text) {
        Ok(_) => panic!("`{key} = {value}` in {table:?} must be an error"),
        Err(error) => error.to_string(),
    }
}

/// Checks that each of `values` for `key` is an error that names the setting in full, in both
/// tables.
fn assert_not_allowed(key: &str, values: &[&str]) {
    for table in TABLES {
        for value in values {
            let error = error_of(table, key, value);
            let setting = format!("{}.{key}", table.name());
            assert!(
                error.starts_with("config: ") && error.contains(&setting),
                "`{key} = {value}` must name `{setting}`: {error}"
            );
        }
    }
}

/// Checks that each of `values`, which have the wrong type for `key`, is an error that names the
/// table and the key, in both tables.
fn assert_wrong_type(key: &str, values: &[&str]) {
    for table in TABLES {
        for value in values {
            let error = error_of(table, key, value);
            assert!(
                error.starts_with("config: ")
                    && error.contains(table.name())
                    && error.contains(key),
                "`{key} = {value}` must name `{}` and `{key}`: {error}",
                table.name()
            );
            assert!(
                !error.contains("unknown field"),
                "`{key}` must be a known key: {error}"
            );
        }
    }
}

// ---------- limits that are read ----------

// 1. Without any of the keys there is no limit at all, also not the 1 second of the default
//    limits.
#[test]
fn without_the_keys_there_are_no_limits() {
    assert_limits("", NO_LIMITS);
}

// 2. Each key alone sets its own limit and leaves the others out.
#[test]
fn each_key_alone_sets_its_own_limit() {
    assert_limits(
        "depth = 5",
        SearchLimits {
            depth: Some(5),
            ..NO_LIMITS
        },
    );
    assert_limits(
        "nodes = 10000",
        SearchLimits {
            nodes: Some(10_000),
            ..NO_LIMITS
        },
    );
    assert_limits(
        "move_seconds = 2.5",
        SearchLimits {
            time: Some(Duration::from_millis(2_500)),
            ..NO_LIMITS
        },
    );
}

// 3. All three can be set together.
#[test]
fn all_three_can_be_set_together() {
    assert_limits(
        "depth = 8\nnodes = 500\nmove_seconds = 1",
        SearchLimits {
            depth: Some(8),
            nodes: Some(500),
            time: Some(Duration::from_secs(1)),
        },
    );
}

// 4. The smallest values: depth 1, 1 node, a thousandth of a second.
#[test]
fn the_smallest_values_are_accepted() {
    assert_limits(
        "depth = 1\nnodes = 1\nmove_seconds = 0.001",
        SearchLimits {
            depth: Some(1),
            nodes: Some(1),
            time: Some(Duration::from_millis(1)),
        },
    );
}

// 5. The largest values: a depth of 32 bits, and the largest whole number of a TOML file.
#[test]
fn the_largest_values_are_accepted() {
    assert_limits(
        &format!("depth = {}\nnodes = {}", u32::MAX, i64::MAX),
        SearchLimits {
            depth: Some(u32::MAX),
            nodes: Some(i64::MAX as u64),
            time: None,
        },
    );
}

// 6. An engine and a match type of the same file each keep their own limits.
#[test]
fn an_engine_and_a_match_type_keep_their_own_limits() {
    let config = read(&file("depth = 3", "nodes = 70"));
    assert_eq!(
        Table::Engine.limits(&config),
        SearchLimits {
            depth: Some(3),
            ..NO_LIMITS
        }
    );
    assert_eq!(
        Table::MatchType.limits(&config),
        SearchLimits {
            nodes: Some(70),
            ..NO_LIMITS
        }
    );
}

// 7. The time of a whole game is not a limit per move, and a limit per move does not change it.
#[test]
fn the_time_of_the_game_stays_apart() {
    let config = read(&file("", "move_seconds = 0.5"));
    let heu = config.match_type("heu").expect("the match type is there");
    assert_eq!(heu.time(), Duration::from_secs(120));
    assert_eq!(heu.limits().time, Some(Duration::from_millis(500)));
}

// ---------- values that are errors ----------

// 8. A depth of 0, below 0, or too large for 32 bits is an error.
#[test]
fn a_depth_outside_its_range_is_an_error() {
    assert_not_allowed("depth", &["0", "-1", "4294967296", "9223372036854775807"]);
}

// 9. 0 nodes, or fewer, is an error.
#[test]
fn nodes_below_1_are_an_error() {
    assert_not_allowed("nodes", &["0", "-1", "-9223372036854775808"]);
}

// 10. A time per move of 0, below 0, or that is no real number of seconds is an error.
#[test]
fn a_time_per_move_not_above_0_is_an_error() {
    assert_not_allowed(
        "move_seconds",
        &["0", "0.0", "-0.5", "-3", "inf", "nan", "1e300"],
    );
}

// 11. A value of the wrong type is an error.
#[test]
fn a_value_of_the_wrong_type_is_an_error() {
    assert_wrong_type("depth", &["\"5\"", "2.5", "true", "[1]"]);
    assert_wrong_type("nodes", &["\"many\"", "1.5", "false"]);
    assert_wrong_type("move_seconds", &["\"1\"", "true", "[1.0]"]);
}

// ---------- the project's own file ----------

// 12. The project's own `arena.toml` is accepted, and the limits of all its engines and match
//     types can be read.
#[test]
fn the_projects_own_config_is_accepted() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../arena.toml");
    let text = fs::read_to_string(&path).expect("arena.toml must be readable");
    // this machine may have fewer processors than the file asks for, which is not the point here
    let text: Vec<&str> = text
        .lines()
        .map(|line| match line.starts_with("parallel_games") {
            true => "parallel_games = 1",
            false => line,
        })
        .collect();
    let config = read(&text.join("\n"));
    assert!(!config.engine_names().is_empty());
    assert!(!config.match_type_names().is_empty());
    for name in config.engine_names() {
        let limits = config.engine(name).expect("a listed engine").limits();
        assert_ne!(limits.depth, Some(0), "{name}");
    }
    for name in config.match_type_names() {
        let limits = config.match_type(name).expect("a listed type").limits();
        assert_ne!(limits.depth, Some(0), "{name}");
    }
}
