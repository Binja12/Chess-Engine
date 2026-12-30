//! # The engines of the config file (arena, Jira B10: `UciEngines`)
//!
//! **What is tested.** The registry that starts the programs named in the config.
//! - `names()` gives the names of the config's engines;
//! - `limits_of`: each limit is the engine's own when it sets one, and the match type's
//!   otherwise, looked at one by one; an unknown engine has none;
//! - `make`: an unknown name and a program that does not exist are errors that name the engine;
//! - `make` starts our real `uci` binary: the player has its name from the config and gives a
//!   legal move, and two calls give two players that do not depend on each other.
//!
//! **The binary.** The first test that needs the `uci` binary builds it with cargo, as in
//! `uci_player_process_tests`. What waits for a process runs on another thread, and the test
//! fails when it is not done after `TIMEOUT`.
//!
//! Run only these tests with `cargo test -p arena --test uci_engines_tests`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use arena::config::ArenaConfig;
use arena::engines::{EngineRegistry, RegistryError};
use arena::game::Player;
use arena::uci_engines::UciEngines;
use board::movegen::legal_moves;
use board::position::{Position, START_FEN};
use engine_api::SearchLimits;

/// How long a test waits for the programs before it fails.
const TIMEOUT: Duration = Duration::from_secs(30);

/// No limit at all.
const NO_LIMITS: SearchLimits = SearchLimits {
    depth: None,
    nodes: None,
    time: None,
};

/// A depth limit of 1 and no other limit.
const DEPTH_1: SearchLimits = SearchLimits {
    depth: Some(1),
    nodes: None,
    time: None,
};

// ---------- the binary and the config ----------

/// The `uci` binary of this workspace, built once per test run. It is taken from the nearest
/// folder above the running test program that has it.
fn uci_binary() -> &'static Path {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the arena crate is inside the workspace");
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "-p", "uci"]).current_dir(workspace);
        // the binary must come from the same kind of build as the tests
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let built = build.output().expect("cargo can be started");
        assert!(
            built.status.success(),
            "`cargo build -p uci` failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let file_name = format!("uci{}", std::env::consts::EXE_SUFFIX);
        let test_program = std::env::current_exe().expect("the running test program has a path");
        test_program
            .ancestors()
            .map(|folder| folder.join(&file_name))
            .find(|binary| binary.is_file())
            .unwrap_or_else(|| panic!("no {file_name} above {}", test_program.display()))
    })
}

/// The settings of a config file whose engines are `engines`, the text of their tables.
fn config(engines: &str) -> ArenaConfig {
    let text = format!(
        "[arena]\n\
         parallel_games = 1\n\
         storage = \"results\"\n\
         rating = \"elo\"\n\
         [openings]\n\
         file = \"book.pgn\"\n\
         {engines}"
    );
    ArenaConfig::from_toml(&text)
        .unwrap_or_else(|error| panic!("the test's config must be accepted: {error}\n{text}"))
}

/// The table of an engine called `name` that is our `uci` binary with the random engine.
fn random_engine(name: &str) -> String {
    format!(
        "[engines.{name}]\nprogram = '{}'\nargs = [\"random\"]\n",
        uci_binary().display()
    )
}

/// The config with one engine called `mine` that has the limits written in `lines`.
fn config_with_limits(lines: &str) -> ArenaConfig {
    config(&format!(
        "[engines.mine]\nprogram = \"not/started\"\n{lines}\n"
    ))
}

/// The error of making the engine called `name`. Panics when it is made.
fn make_error(engines: &UciEngines, name: &str) -> RegistryError {
    match engines.make(name) {
        Ok(_) => panic!("making {name} must be an error"),
        Err(error) => error,
    }
}

/// Runs `work` on another thread and gives its result. Fails when it takes longer than `TIMEOUT`.
fn within_the_timeout<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(work());
    });
    match receiver.recv_timeout(TIMEOUT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => panic!("not done within {TIMEOUT:?}"),
        // the work failed: fail this test with the same message
        Err(RecvTimeoutError::Disconnected) => match worker.join() {
            Err(failure) => std::panic::resume_unwind(failure),
            Ok(()) => panic!("the work ended without a result"),
        },
    }
}

/// Starts a game with `player` and checks that it gives a legal move from the start position.
fn assert_plays(player: &mut dyn Player) {
    let start = Position::from_fen(START_FEN).expect("the start position is a position");
    player.new_game().expect("the player must be ready");
    let mv = player
        .next_move(&start, &start, &[], None)
        .expect("the player must give a move");
    assert!(
        legal_moves(&mut start.clone()).as_slice().contains(&mv),
        "{mv} must be legal"
    );
}

// ---------- names ----------

// 1. The registry knows exactly the engines of the config.
#[test]
fn the_names_are_the_names_of_the_config() {
    let config = config(
        "[engines.stockfish1320]\nprogram = \"a\"\n\
         [engines.ab]\nprogram = \"b\"\n\
         [engines.random]\nprogram = \"c\"\n",
    );
    let mut names = UciEngines::new(&config, NO_LIMITS).names();
    names.sort();
    assert_eq!(names, ["ab", "random", "stockfish1320"]);
}

// 2. A config without engines gives no names.
#[test]
fn a_config_without_engines_gives_no_names() {
    let config = config("");
    assert!(UciEngines::new(&config, NO_LIMITS).names().is_empty());
}

// ---------- limits ----------

// 3. Every mix of limits set by the engine and by the match type: each limit is the engine's
//    when it has one, else the match type's, else none.
#[test]
fn each_limit_is_the_engines_own_or_the_match_types() {
    // one bit per limit: is it set?
    for own in 0..8 {
        let mut lines = String::new();
        for (bit, line) in ["depth = 3", "nodes = 300", "move_seconds = 0.25"]
            .into_iter()
            .enumerate()
        {
            if own & (1 << bit) != 0 {
                lines.push_str(line);
                lines.push('\n');
            }
        }
        let config = config_with_limits(&lines);
        for shared in 0..8 {
            let is_own = |bit: u32| own & (1 << bit) != 0;
            let is_shared = |bit: u32| shared & (1 << bit) != 0;
            let of_match_type = SearchLimits {
                depth: is_shared(0).then_some(9),
                nodes: is_shared(1).then_some(900),
                time: is_shared(2).then_some(Duration::from_secs(9)),
            };
            let expected = SearchLimits {
                depth: is_own(0).then_some(3).or(of_match_type.depth),
                nodes: is_own(1).then_some(300).or(of_match_type.nodes),
                time: is_own(2)
                    .then_some(Duration::from_millis(250))
                    .or(of_match_type.time),
            };
            assert_eq!(
                UciEngines::new(&config, of_match_type).limits_of("mine"),
                Some(expected),
                "the engine sets `{lines}`, the match type {of_match_type:?}"
            );
        }
    }
}

// 4. The limits of one engine are not given to another.
#[test]
fn engines_do_not_share_their_own_limits() {
    let config = config(
        "[engines.deep]\nprogram = \"a\"\ndepth = 7\n\
         [engines.plain]\nprogram = \"b\"\n",
    );
    let engines = UciEngines::new(&config, DEPTH_1);
    assert_eq!(engines.limits_of("deep").unwrap().depth, Some(7));
    assert_eq!(engines.limits_of("plain"), Some(DEPTH_1));
}

// 5. An engine that is not in the config has no limits.
#[test]
fn an_unknown_engine_has_no_limits() {
    let config = config_with_limits("depth = 3");
    let engines = UciEngines::new(&config, DEPTH_1);
    for name in ["other", "", "MINE"] {
        assert_eq!(engines.limits_of(name), None, "`{name}`");
    }
}

// ---------- making engines ----------

// 6. Making an engine that is not in the config is an error that names it.
#[test]
fn making_an_unknown_engine_is_an_error_that_names_it() {
    let config = config_with_limits("");
    let error = make_error(&UciEngines::new(&config, DEPTH_1), "nobody");
    assert_eq!(error.name(), "nobody");
    assert!(error.to_string().contains("nobody"), "{error}");
}

// 7. Making an engine whose program does not exist is an error that names the engine.
#[test]
fn a_program_that_does_not_exist_is_an_error_that_names_the_engine() {
    let config = config_with_limits("");
    let error = make_error(&UciEngines::new(&config, DEPTH_1), "mine");
    assert_eq!(error.name(), "mine");
    assert!(error.to_string().contains("mine"), "{error}");
}

// 8. A made engine has its name from the config, not the program's own, and plays.
#[test]
fn a_made_engine_has_its_config_name_and_plays() {
    let table = random_engine("little-one");
    within_the_timeout(move || {
        let config = config(&table);
        let mut player = UciEngines::new(&config, DEPTH_1)
            .make("little-one")
            .unwrap_or_else(|error| panic!("the engine must start: {error}"));
        assert_eq!(player.name(), "little-one");
        assert_plays(player.as_mut());
    });
}

// 9. Two calls give two players: the second still plays after the first one is gone.
#[test]
fn two_calls_give_two_players() {
    let table = random_engine("twin");
    within_the_timeout(move || {
        let config = config(&table);
        let engines = UciEngines::new(&config, DEPTH_1);
        let make = || {
            engines
                .make("twin")
                .unwrap_or_else(|error| panic!("the engine must start: {error}"))
        };
        let (mut first, mut second) = (make(), make());
        assert_plays(first.as_mut());
        assert_plays(second.as_mut());
        drop(first);
        assert_plays(second.as_mut());
    });
}
