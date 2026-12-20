//! # Our own `uci` binary plays through the adapter (arena, Jira B3: `UciPlayer::start`)
//!
//! **What is tested.** `UciPlayer::start(name, config, limits)` with a real program: the `uci`
//! binary of this workspace, started as `uci ab` or `uci random` the way `arena.toml` names it.
//! - a program file that does not exist is an error with the engine's name;
//! - a program that ends at once (the binary started with an engine it does not have) is an error
//!   with the engine's name;
//! - an option of the config that the program does not announce is an error that names it;
//! - `uci ab` with a depth limit answers a legal move from the start position after `new_game()`,
//!   and the player's name is the one from the config;
//! - it answers for the position it is given: after moves with Black to move, and from a FEN;
//! - `uci random` told a clock answers a legal move;
//! - `process_id()` is the id of a running process, and after the player is dropped that process
//!   has ended: right after starting, and after a move.
//!
//! **The binary.** `CARGO_BIN_EXE_uci` does not exist in this crate, so the first test that needs
//! the binary builds it (`cargo build -p uci`, with the cargo that runs the tests) and takes it
//! from the folder of this run's binaries: the nearest folder above the running test program that
//! has it (`target/debug`).
//!
//! **No test hangs.** Everything that waits for a process runs on another thread, and the test
//! fails when it is not done after `TIMEOUT`.
//!
//! Run only these tests with `cargo test -p arena --test uci_player_process_tests`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use arena::config::ArenaConfig;
use arena::engines::RegistryError;
use arena::game::{Clock, Player};
use arena::uci_player::UciPlayer;
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::SearchLimits;

/// How long a test waits for a program to start, answer and end before it fails.
const TIMEOUT: Duration = Duration::from_secs(30);

/// How long the system's process list may still show a process after its player was dropped.
const GRACE: Duration = Duration::from_secs(3);

/// A depth limit of 2 and no other limit.
const DEPTH_2: SearchLimits = SearchLimits {
    depth: Some(2),
    nodes: None,
    time: None,
};

/// A depth limit of 1 and no other limit.
const DEPTH_1: SearchLimits = SearchLimits {
    depth: Some(1),
    nodes: None,
    time: None,
};

/// No limit at all.
const NO_LIMITS: SearchLimits = SearchLimits {
    depth: None,
    nodes: None,
    time: None,
};

/// Black to move mates with `Ra1#` (a8a1): the white king is shut in by its own pawns.
const BLACK_MATES_IN_ONE: &str = "r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1";

// ---------- the binary and the config ----------

/// The `uci` binary of this workspace, built once per test run with the cargo that runs the
/// tests. It is taken from the nearest folder above the running test program that has it: the
/// test program runs from somewhere inside `target/debug`, where cargo puts the binaries.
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
            .unwrap_or_else(|| {
                panic!(
                    "no {file_name} in a folder above {}",
                    test_program.display()
                )
            })
    })
}

/// The text of a config file with one engine called `name`: `program` started with `args`, and
/// given `options` (the inside of a TOML table, e.g. `Hash = 64`; empty for no options).
fn config_text(name: &str, program: &Path, args: &[&str], options: &str) -> String {
    let program = program.to_str().expect("the program's path is text");
    assert!(
        !program.contains('\''),
        "the program's path must fit in a TOML literal string: {program}"
    );
    let args: Vec<String> = args.iter().map(|arg| format!("\"{arg}\"")).collect();
    format!(
        "[arena]\n\
         parallel_games = 1\n\
         storage = \"results\"\n\
         rating = \"elo\"\n\
         \n\
         [openings]\n\
         file = \"openings/8moves_v3.pgn\"\n\
         \n\
         [engines.{name}]\n\
         program = '{program}'\n\
         args = [{}]\n\
         options = {{ {options} }}\n",
        args.join(", ")
    )
}

/// The answer of `UciPlayer::start` for the engine called `name` of a config in which it is
/// `program` started with `args` and given `options`.
fn start(
    name: &str,
    program: &Path,
    args: &[&str],
    options: &str,
    limits: SearchLimits,
) -> Result<UciPlayer, RegistryError> {
    let text = config_text(name, program, args, options);
    let config = ArenaConfig::from_toml(&text)
        .unwrap_or_else(|error| panic!("the test's config must be accepted, but: {error}\n{text}"));
    let engine = config
        .engine(name)
        .expect("the config has the engine it was written with");
    UciPlayer::start(name, engine, limits)
}

/// The player called `name` that is our `uci` binary started with `args`, without options.
/// Panics when starting is an error.
fn start_uci(name: &str, args: &[&str], limits: SearchLimits) -> UciPlayer {
    start(name, uci_binary(), args, "", limits)
        .unwrap_or_else(|error| panic!("starting the uci binary must work, but: {error}"))
}

/// The error of starting the engine called `name`. Panics when starting works.
fn start_error(name: &str, program: &Path, args: &[&str], options: &str) -> RegistryError {
    match start(name, program, args, options, DEPTH_1) {
        Ok(_) => panic!("starting {name} must be an error"),
        Err(error) => error,
    }
}

// ---------- waiting, and looking for a process ----------

/// Runs `work` on another thread and gives its result. Fails when it is not done after
/// `TIMEOUT`, so a program that does not answer or does not end fails the test instead of
/// hanging it.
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

/// True while the system's process list shows a running process with this id.
#[cfg(windows)]
fn is_running(process_id: u32) -> bool {
    let listed = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {process_id}"), "/FO", "CSV", "/NH"])
        .output()
        .expect("tasklist can be started");
    // one line per process: "uci.exe","1234","Console","1","5,000 K"
    String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{process_id}\""))
}

/// True while the system's process list shows a running process with this id.
#[cfg(not(windows))]
fn is_running(process_id: u32) -> bool {
    let listed = Command::new("ps")
        .args(["-o", "stat=", "-p", &process_id.to_string()])
        .output()
        .expect("ps can be started");
    // a process that has ended and was not collected yet is still listed, as `Z`
    let state = String::from_utf8_lossy(&listed.stdout).trim().to_string();
    !state.is_empty() && !state.starts_with('Z')
}

/// Checks that the process with this id has ended, giving the system's process list `GRACE` to
/// stop showing it.
fn assert_has_ended(process_id: u32) {
    let deadline = Instant::now() + GRACE;
    while is_running(process_id) {
        assert!(
            Instant::now() < deadline,
            "the process {process_id} still runs {GRACE:?} after its player was dropped"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

// ---------- positions and moves ----------

/// The position of `fen`.
fn position(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|error| panic!("{fen} must be a position: {error}"))
}

/// The legal move of `pos` written `text` in UCI form (`e2e4`, `c7c8q`). Panics when `pos` has no
/// such legal move: a test relies on a line that cannot be played.
fn legal(pos: &Position, text: &str) -> Move {
    // `legal_moves` plays each move to test it, so it needs a copy it may change
    let moves = legal_moves(&mut pos.clone());
    *moves
        .as_slice()
        .iter()
        .find(|mv| mv.to_string() == text)
        .unwrap_or_else(|| panic!("{text} must be a legal move in {}", pos.to_fen()))
}

/// Asks `player` for its move after `moves` (UCI text) were played from the position of `fen`,
/// told `clock`, and checks that the answer is a legal move of the position on the board.
fn assert_answers_a_legal_move(
    player: &mut UciPlayer,
    fen: &str,
    moves: &[&str],
    clock: Option<Clock>,
) {
    let start = position(fen);
    let mut pos = start.clone();
    let mut played = Vec::new();
    for text in moves {
        let mv = legal(&pos, text);
        pos.make_move(mv);
        played.push(mv);
    }
    let answer = player
        .next_move(&pos, &start, &played, clock)
        .unwrap_or_else(|| panic!("no move in {}", pos.to_fen()));
    assert!(
        legal_moves(&mut pos.clone()).as_slice().contains(&answer),
        "{answer} is not a legal move in {}",
        pos.to_fen()
    );
}

// ---------- starting goes wrong ----------

// 1. A program file that does not exist: starting is an error with the engine's name.
#[test]
fn a_program_file_that_does_not_exist_is_an_error() {
    let error = within_the_timeout(|| {
        let missing = std::env::temp_dir().join("there-is-no-such-chess-program.exe");
        assert!(!missing.exists(), "{} must not exist", missing.display());
        start_error("ghost", &missing, &["ab"], "")
    });
    assert_eq!(error.name(), "ghost");
    let text = error.to_string();
    assert!(text.starts_with("engine ghost: "), "{text}");
}

// 2. A program that ends at once without saying anything (our binary, started with an engine it
//    does not have): starting is an error with the engine's name.
#[test]
fn a_program_that_ends_at_once_is_an_error() {
    let binary = uci_binary();
    let error = within_the_timeout(|| start_error("wrong-args", binary, &["nosuch"], ""));
    assert_eq!(error.name(), "wrong-args");
}

// 3. An option of the config that the program does not announce: starting is an error with the
//    engine's name, and its text names the option.
#[test]
fn an_option_our_binary_does_not_announce_is_an_error_that_names_it() {
    let binary = uci_binary();
    let error =
        within_the_timeout(|| start_error("ab-tuned", binary, &["ab"], "NoSuchOptionAtAll = 7"));
    assert_eq!(error.name(), "ab-tuned");
    let text = error.to_string();
    assert!(text.contains("NoSuchOptionAtAll"), "{text}");
}

// ---------- playing ----------

// 4. `uci ab` with a depth limit of 2 answers a legal move from the start position after
//    `new_game()`, and the player's name is the engine's name in the config.
#[test]
fn engine_a_answers_a_legal_move_from_the_start_position() {
    uci_binary();
    within_the_timeout(|| {
        let mut player = start_uci("ab-depth-2", &["ab"], DEPTH_2);
        assert_eq!(player.name(), "ab-depth-2");
        player
            .new_game()
            .expect("the player is ready for a new game");
        assert_answers_a_legal_move(&mut player, START_FEN, &[], None);
    });
}

// 5. The program answers for the position it is given: with Black to move after the game's
//    moves, and, in a second game, from a FEN with Black to move.
#[test]
fn engine_a_answers_for_the_position_it_is_given() {
    uci_binary();
    within_the_timeout(|| {
        let mut player = start_uci("ab", &["ab"], DEPTH_1);
        player
            .new_game()
            .expect("the player is ready for a new game");
        assert_answers_a_legal_move(&mut player, START_FEN, &["e2e4"], None);
        assert_answers_a_legal_move(&mut player, START_FEN, &["e2e4", "e7e5", "g1f3"], None);

        player
            .new_game()
            .expect("the player is ready for a new game");
        assert_answers_a_legal_move(&mut player, BLACK_MATES_IN_ONE, &[], None);
    });
}

// 6. `uci random`, without limits and told a clock, answers a legal move.
#[test]
fn the_random_engine_told_a_clock_answers_a_legal_move() {
    uci_binary();
    within_the_timeout(|| {
        let mut player = start_uci("random", &["random"], NO_LIMITS);
        player
            .new_game()
            .expect("the player is ready for a new game");
        let clock = Clock::new(
            Duration::from_secs(120),
            Duration::from_secs(119),
            Duration::from_secs(1),
            Duration::from_secs(1),
        );
        assert_answers_a_legal_move(&mut player, START_FEN, &["e2e4"], Some(clock));
    });
}

// ---------- the process ----------

// 7. A started player has the id of a running process, and after the player is dropped that
//    process has ended. Dropping returns: it does not hang.
#[test]
fn dropping_a_started_player_ends_its_process() {
    uci_binary();
    within_the_timeout(|| {
        let player = start_uci("ab", &["ab"], DEPTH_1);
        let process_id = player
            .process_id()
            .expect("a started player has a process id");
        assert!(
            is_running(process_id),
            "the process {process_id} must run while its player lives"
        );
        drop(player);
        assert_has_ended(process_id);
    });
}

// 8. The same after the player has played: its process ends when it is dropped.
#[test]
fn dropping_a_player_after_a_move_ends_its_process() {
    uci_binary();
    within_the_timeout(|| {
        let mut player = start_uci("ab", &["ab"], DEPTH_1);
        player
            .new_game()
            .expect("the player is ready for a new game");
        assert_answers_a_legal_move(&mut player, START_FEN, &[], None);
        let process_id = player
            .process_id()
            .expect("a started player has a process id");
        assert!(
            is_running(process_id),
            "the process {process_id} must run while its player lives"
        );
        drop(player);
        assert_has_ended(process_id);
    });
}
