//! # Our `uci` binary plays the same moves as the engine called directly (arena, Jira B3)
//!
//! **What is tested.** Engine A asked in two ways gives the same answers: as the program `uci ab`
//! through `UciPlayer::start`, and as `engine_ab::AbEngine` through `EnginePlayer`, both with the
//! same depth limit and no other limit.
//! - one question, asked both ways after `new_game()` with the same position, start and moves,
//!   gets the same move, and that move is legal: from the start position, after the game's moves
//!   with White and with Black to move, after a line that came back to a position it had before,
//!   from a FEN with either color to move, with moves played from a FEN, and where a capture or a
//!   mate in one is there;
//! - the same holds at each depth limit from 1 to `DEPTH`;
//! - a whole game through `play_game` without clocks, the binary against itself and the engine
//!   against itself, from the same opening: the same moves in the same order, the same result and
//!   the same reason. From the start position, from openings with moves after which White or
//!   Black moves first, from an opening from a FEN, and from an ending in which one side is far
//!   ahead.
//!
//! **The limits.** The adapter sends a depth limit alone as `go depth N`, and the binary hands the
//! engine exactly that: a depth, no node limit and no time limit. The engine that is called
//! directly gets the same three (`depth_limit`).
//!
//! **The binary.** `CARGO_BIN_EXE_uci` does not exist in this crate, so the first test that needs
//! the binary builds it (`cargo build -p uci`, with the cargo that runs the tests) and takes it
//! from the folder of this run's binaries: the nearest folder above the running test program that
//! has it (`target/debug`).
//!
//! **No test hangs.** Everything that waits for a process runs on another thread, and the test
//! fails when it is not done after `TIMEOUT`.
//!
//! Run only these tests with `cargo test -p arena --test uci_same_moves_tests`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use arena::config::ArenaConfig;
use arena::game::{EnginePlayer, Player, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use arena::uci_player::UciPlayer;
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_ab::AbEngine;
use engine_api::SearchLimits;

/// How long a test waits for the programs to start, answer and end before it fails.
const TIMEOUT: Duration = Duration::from_secs(120);

/// The depth limit of the tests that use one depth, and the deepest one of the test that uses
/// several.
const DEPTH: u32 = 3;

/// Both sides develop and castle king-side: 16 moves from the start position, White to move
/// after them.
const LONG_LINE: [&str; 16] = [
    "e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "f8c5", "e1g1", "g8f6", "d2d3", "e8g8", "c1g5", "h7h6",
    "g5h4", "d7d6", "b1c3", "c8g4",
];

/// The knights go out and come back, twice out: the start position was on the board twice, and
/// so was the position after these moves. White to move.
const KNIGHTS_OUT_AND_BACK: [&str; 6] = ["g1f3", "g8f6", "f3g1", "f6g8", "g1f3", "g8f6"];

/// A middle game with many captures and castling to both sides for both colors, White to move.
const MIDDLE_GAME_WHITE: &str =
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// The same middle game with Black to move.
const MIDDLE_GAME_BLACK: &str =
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1";

/// A rook ending with pawns, White to move.
const ROOK_ENDING: &str = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";

/// A white pawn on a7 that can promote on a8.
const PAWN_ON_A7: &str = "4k3/P7/8/8/8/8/8/4K3 w - - 0 1";

/// Black to move mates with `Ra1#` (a8a1): the white king is shut in by its own pawns.
const BLACK_MATES_IN_ONE: &str = "r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1";

/// White to move mates with `Ra8#` (a1a8): the black king is shut in by its own pawns.
const WHITE_MATES_IN_ONE: &str = "6k1/5ppp/8/8/8/8/8/R3K3 w - - 0 1";

/// White to move can take the black queen with its pawn (e4d5).
const WHITE_CAN_TAKE_THE_QUEEN: &str = "4k3/8/8/3q4/4P3/8/8/4K3 w - - 0 1";

/// Black to move can take the white queen with its knight (f6d5).
const BLACK_CAN_TAKE_THE_QUEEN: &str = "4k3/8/5n2/3Q4/8/8/8/4K3 b - - 0 1";

/// Two white rooks against the bare black king on its back rank, White to move.
const TWO_ROOKS_AGAINST_A_KING: &str = "6k1/8/8/8/8/8/R7/1R2K3 w - - 0 1";

/// The Italian opening after three moves of each side, before the FEN's own move counters start
/// again: Black to move.
const ITALIAN_BLACK_TO_MOVE: &str =
    "r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R b KQkq - 3 3";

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

/// The text of a config file with one engine called `name`: our `uci` binary started as `uci ab`,
/// without options.
fn config_text(name: &str) -> String {
    let program = uci_binary().to_str().expect("the program's path is text");
    assert!(
        !program.contains('\''),
        "the program's path must fit in a TOML literal string: {program}"
    );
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
         args = [\"ab\"]\n"
    )
}

/// The player called `name` that is our `uci` binary started as `uci ab`, with `limits`. Panics
/// when starting is an error.
fn start_engine_a(name: &str, limits: SearchLimits) -> UciPlayer {
    let text = config_text(name);
    let config = ArenaConfig::from_toml(&text)
        .unwrap_or_else(|error| panic!("the test's config must be accepted, but: {error}\n{text}"));
    let engine = config
        .engine(name)
        .expect("the config has the engine it was written with");
    UciPlayer::start(name, engine, limits)
        .unwrap_or_else(|error| panic!("starting the uci binary must work, but: {error}"))
}

/// The limits both ways of asking get: `depth` half-moves, no node limit and no time limit. A
/// depth limit alone reaches the binary as `go depth N`, and the binary searches with exactly
/// these three.
fn depth_limit(depth: u32) -> SearchLimits {
    SearchLimits {
        depth: Some(depth),
        nodes: None,
        time: None,
    }
}

// ---------- waiting ----------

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

// ---------- a player that is ready ----------

/// What a player's `new_game()` gives back. These tests only start games with players that can
/// play, so whatever comes back must say the player is ready.
trait Readiness {
    /// Fails the test when `who` is not ready for its new game.
    fn must_be_ready(self, who: &str);
}

/// A `new_game()` that gives nothing back has nothing to say against the player.
impl Readiness for () {
    fn must_be_ready(self, _who: &str) {}
}

/// A `new_game()` that can say what went wrong must not have said it.
impl Readiness for Result<(), String> {
    fn must_be_ready(self, who: &str) {
        if let Err(problem) = self {
            panic!("{who} must be ready for a new game, but: {problem}");
        }
    }
}

// ---------- positions, moves and openings ----------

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

/// The opening that plays `moves` (UCI text) from the position of `fen`. Every move must be legal.
fn opening(fen: &str, moves: &[&str]) -> Opening {
    let start = position(fen);
    let mut pos = start.clone();
    let mut played = Vec::new();
    for text in moves {
        let mv = legal(&pos, text);
        pos.make_move(mv);
        played.push(mv);
    }
    Opening::new(start, played)
}

/// The position after `moves` from `start`: reached by playing them, so it carries their history.
fn position_after(start: &Position, moves: &[Move]) -> Position {
    let mut pos = start.clone();
    for &mv in moves {
        pos.make_move(mv);
    }
    pos
}

/// The moves as UCI text (e.g. `e2e4`), to compare and for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// The moves of `record` without their times, in the order they were played.
fn played(record: &GameRecord) -> Vec<Move> {
    record.moves().iter().map(|played| played.mv()).collect()
}

// ---------- one question, asked both ways ----------

/// One question for a player: the game so far, as a start position (FEN) and the moves played
/// from it (UCI text).
type Question<'a> = (&'a str, &'a [&'a str]);

/// The answer of `player` to a question it is asked as the first one of a new game: the position
/// after `moves` from `start`, told that start and those moves, without a clock.
fn first_answer(player: &mut dyn Player, start: &Position, moves: &[Move]) -> Option<Move> {
    let name = player.name().to_string();
    player.new_game().must_be_ready(&name);
    let pos = position_after(start, moves);
    player.next_move(&pos, start, moves, None)
}

/// Asks every question both ways with a depth limit of `depth`: our binary through the adapter,
/// and the engine directly. Checks for each question that both give the same move, and that it is
/// a legal move of the position.
fn assert_same_answers(depth: u32, questions: &[Question]) {
    uci_binary();
    // the questions as openings, and as text for the failure messages: the work runs on another
    // thread, which takes what it needs with it
    let questions: Vec<(Opening, String)> = questions
        .iter()
        .map(|(fen, moves)| {
            let case = format!("depth {depth}, from {fen} after {moves:?}");
            (opening(fen, moves), case)
        })
        .collect();
    within_the_timeout(move || {
        let mut through_uci = start_engine_a("ab-through-uci", depth_limit(depth));
        let mut engine = AbEngine::new();
        let mut direct = EnginePlayer::new(&mut engine, depth_limit(depth));
        for (line, case) in &questions {
            let from_the_binary = first_answer(&mut through_uci, line.start(), line.moves());
            let from_the_engine = first_answer(&mut direct, line.start(), line.moves());

            let pos = position_after(line.start(), line.moves());
            let answer =
                from_the_engine.unwrap_or_else(|| panic!("{case}: the engine has no move"));
            assert!(
                legal_moves(&mut pos.clone()).as_slice().contains(&answer),
                "{case}: {answer} is not a legal move"
            );
            assert_eq!(
                from_the_binary.map(|mv| mv.to_string()),
                Some(answer.to_string()),
                "{case}: the binary's move (left) is not the engine's (right)"
            );
            assert_eq!(
                from_the_binary,
                Some(answer),
                "{case}: the same text, but not the same kind of move"
            );
        }
    });
}

// ---------- a whole game, played both ways ----------

/// A store that keeps the saved games in memory.
#[derive(Default)]
struct MemoryStore {
    saved: Vec<GameRecord>,
}

impl Store for MemoryStore {
    fn save_game(&mut self, game: &GameRecord) -> Result<(), StoreError> {
        self.saved.push(game.clone());
        Ok(())
    }

    fn games(&self) -> Result<Vec<GameRecord>, StoreError> {
        Ok(self.saved.clone())
    }
}

/// How a game went: its moves as UCI text, in order, its result and its reason.
type Game = (Vec<String>, GameResult, Reason);

/// Plays one game between `white` and `black` from `opening` without clocks, and gives how it
/// went.
fn game_between(white: &mut dyn Player, black: &mut dyn Player, opening: &Opening) -> Game {
    let mut store = MemoryStore::default();
    let record = play_game(white, black, opening, None, &mut store)
        .unwrap_or_else(|error| panic!("the game must end with a record, but: {error}"));
    assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
    (texts(&played(&record)), record.result(), record.reason())
}

/// Plays the game from the opening of `fen` and `moves` both ways with a depth limit of `DEPTH`:
/// our binary against itself through the adapter, and the engine against itself directly. Checks
/// that both are the same game: the same moves in the same order, the same result and the same
/// reason.
fn assert_same_game(fen: &'static str, moves: &'static [&'static str]) {
    uci_binary();
    within_the_timeout(move || {
        let opening = opening(fen, moves);

        let mut white = start_engine_a("ab-white", depth_limit(DEPTH));
        let mut black = start_engine_a("ab-black", depth_limit(DEPTH));
        let through_uci = game_between(&mut white, &mut black, &opening);

        let (mut white_engine, mut black_engine) = (AbEngine::new(), AbEngine::new());
        let mut white = EnginePlayer::new(&mut white_engine, depth_limit(DEPTH));
        let mut black = EnginePlayer::new(&mut black_engine, depth_limit(DEPTH));
        let direct = game_between(&mut white, &mut black, &opening);

        let (uci_moves, uci_result, uci_reason) = through_uci;
        let (direct_moves, direct_result, direct_reason) = direct;
        // the first move that differs says more than two long lists
        let same_so_far = uci_moves
            .iter()
            .zip(&direct_moves)
            .take_while(|(one, other)| one == other)
            .count();
        assert_eq!(
            uci_moves.get(same_so_far),
            direct_moves.get(same_so_far),
            "from {fen} after {moves:?}: move {} of the game differs, the binary's (left) and \
             the engine's (right), after {:?}",
            same_so_far + 1,
            &uci_moves[..same_so_far]
        );
        assert_eq!(uci_moves, direct_moves, "from {fen} after {moves:?}");
        assert_eq!(uci_result, direct_result, "from {fen} after {moves:?}");
        assert_eq!(uci_reason, direct_reason, "from {fen} after {moves:?}");
    });
}

// ---------- one question ----------

// 1. From the start position, without a move played.
#[test]
fn the_same_move_from_the_start_position() {
    assert_same_answers(DEPTH, &[(START_FEN, &[])]);
}

// 2. After the game's moves, with Black to move and with White to move: one move, three, four,
//    five, and a long line in which both sides castled.
#[test]
fn the_same_move_after_the_games_moves_with_either_color_to_move() {
    assert_same_answers(
        DEPTH,
        &[
            (START_FEN, &["e2e4"]),
            (START_FEN, &["e2e4", "e7e5", "g1f3"]),
            (START_FEN, &["d2d4", "d7d5", "c2c4", "d5c4"]),
            (START_FEN, &["e2e4", "e7e5", "g1f3", "b8c6", "f1c4"]),
            (START_FEN, &LONG_LINE),
        ],
    );
}

// 3. After a line that came back to positions it had before, so that a move can repeat a position
//    again: the moves played matter, not only the position on the board. With White to move, and
//    one move later with Black to move.
#[test]
fn the_same_move_where_a_position_can_be_repeated() {
    assert_same_answers(
        DEPTH,
        &[
            (START_FEN, &KNIGHTS_OUT_AND_BACK),
            (START_FEN, &KNIGHTS_OUT_AND_BACK[..5]),
            (START_FEN, &KNIGHTS_OUT_AND_BACK[..4]),
        ],
    );
}

// 4. From a FEN, without a move played: a middle game with White and with Black to move, and an
//    ending.
#[test]
fn the_same_move_from_a_fen_with_either_color_to_move() {
    assert_same_answers(
        DEPTH,
        &[
            (MIDDLE_GAME_WHITE, &[]),
            (MIDDLE_GAME_BLACK, &[]),
            (ROOK_ENDING, &[]),
            (ITALIAN_BLACK_TO_MOVE, &[]),
        ],
    );
}

// 5. From a FEN with moves played after it: a promotion among them, and a FEN with Black to move
//    first.
#[test]
fn the_same_move_after_moves_played_from_a_fen() {
    assert_same_answers(
        DEPTH,
        &[
            (PAWN_ON_A7, &["a7a8q", "e8e7"]),
            (PAWN_ON_A7, &["e1d2"]),
            (ITALIAN_BLACK_TO_MOVE, &["g8f6", "d2d3"]),
            (MIDDLE_GAME_WHITE, &["e1g1"]),
        ],
    );
}

// 6. Where there is something to win at once: a mate in one for Black and for White, a queen to
//    take for White and for Black, and a pawn to take after the game's moves.
#[test]
fn the_same_move_where_a_mate_or_a_capture_is_there() {
    assert_same_answers(
        DEPTH,
        &[
            (BLACK_MATES_IN_ONE, &[]),
            (WHITE_MATES_IN_ONE, &[]),
            (WHITE_CAN_TAKE_THE_QUEEN, &[]),
            (BLACK_CAN_TAKE_THE_QUEEN, &[]),
            (START_FEN, &["e2e4", "d7d5"]),
        ],
    );
}

// 7. The same at every depth limit below `DEPTH`: the limit that is set is the limit both ways
//    search with.
#[test]
fn the_same_move_at_each_smaller_depth_limit() {
    for depth in 1..DEPTH {
        assert_same_answers(
            depth,
            &[
                (START_FEN, &[]),
                (START_FEN, &["e2e4", "e7e5", "g1f3"]),
                (START_FEN, &KNIGHTS_OUT_AND_BACK),
                (MIDDLE_GAME_WHITE, &[]),
                (MIDDLE_GAME_BLACK, &[]),
                (BLACK_MATES_IN_ONE, &[]),
                (WHITE_CAN_TAKE_THE_QUEEN, &[]),
            ],
        );
    }
}

// ---------- a whole game ----------

// 8. A whole game from the start position, without opening moves.
#[test]
fn a_whole_game_from_the_start_position_is_the_same_game_both_ways() {
    assert_same_game(START_FEN, &[]);
}

// 9. A whole game from an opening with moves, White to move after them.
#[test]
fn a_whole_game_after_an_opening_is_the_same_game_both_ways() {
    assert_same_game(START_FEN, &["d2d4", "g8f6", "c2c4", "e7e6"]);
}

// 10. A whole game from an opening that starts from a FEN with Black to move, with one opening
//     move after which White moves first.
#[test]
fn a_whole_game_from_a_fen_opening_is_the_same_game_both_ways() {
    assert_same_game(ITALIAN_BLACK_TO_MOVE, &["f8c5"]);
}

// 11. A whole game from an opening with an odd number of moves: Black moves first.
#[test]
fn a_whole_game_with_black_to_move_first_is_the_same_game_both_ways() {
    assert_same_game(START_FEN, &["e2e4", "c7c5", "g1f3"]);
}

// 12. A whole game from an ending in which one side is far ahead: two rooks against a bare king.
#[test]
fn a_whole_game_from_a_won_ending_is_the_same_game_both_ways() {
    assert_same_game(TWO_ROOKS_AGAINST_A_KING, &[]);
}
