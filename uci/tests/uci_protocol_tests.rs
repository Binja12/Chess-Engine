//! # UCI protocol (CE-10, subtasks CE-91, CE-92 and CE-94)
//!
//! **What is tested.** `uci::run`, fed commands as text the way a GUI sends them, with a spy
//! engine that records what it is asked:
//! - `uci` answers with the program's and the engine's name, the author, the engine's settings
//!   and the UCI layer's own `stop_search_flag` as `option` lines, then `uciok`; `isready` answers
//!   `readyok`;
//! - `position startpos` and `position fen` (6 or 4 fields), with or without `moves`, give the
//!   engine exactly that position, special moves included (castling, en passant, promotion,
//!   under-promotion); the moves are played, so the position carries their history (a
//!   repetition shows);
//! - a move that is not legal keeps the moves before it and drops the rest, and an unreadable
//!   `position` keeps the old position, both with an `info string`; `ucinewgame` goes back to
//!   the start position and tells the engine;
//! - `go` asks for one move and answers `bestmove`: with the limits it gives (depth, nodes,
//!   movetime), or `None` when it gives none so the engine uses its own; words it does not use
//!   are skipped; `bestmove 0000` when there is no legal move; what the engine reports while it
//!   searches comes out as `info` lines, before `bestmove`; the engine's run flag is `true` when
//!   it is asked; `stop` when nothing is searching answers an `info string`;
//! - `setoption` passes a value to the engine only after checking it against the engine's
//!   settings (name in any case, spaces allowed; a number in range, or true / false), and
//!   reports anything else with an `info string`; `stop_search_flag` is the UCI layer's own setting
//!   and never reaches the engine;
//! - spaces, tabs, Windows line endings and empty lines do not matter; unknown commands and words
//!   are skipped, as the UCI spec asks; `quit` ends the session.
//!
//! Every expected position was computed with the board crate and checked with the `chess` crate
//! before this file was written.
//!
//! Stopping a search that runs is tested in `uci_stop_tests.rs`.
//!
//! Run only these tests with `cargo test -p uci --test uci_protocol_tests`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use board::movegen::legal_moves;
use board::moves::{Move, QUIET};
use board::position::{Position, START_FEN};
use engine_api::{Engine, EngineOption, OptionKind, OptionValue, Score, SearchInfo, SearchLimits};

/// Kiwipete (perft position 2): a busy middlegame position.
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// The position after 1. e4, Black to move.
const AFTER_E4: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";

/// The position after 1. e4 e5, White to move.
const AFTER_E4_E5: &str = "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2";

/// What the spy engine was asked in one `get_moves_with_info` call.
#[derive(Debug)]
struct Question {
    /// The position, as FEN.
    fen: String,
    /// Whether the position is a threefold repetition: only a position reached by playing moves
    /// can be one, since a FEN has no history.
    repetition: bool,
    /// How many moves were asked for.
    n: usize,
    /// The limits passed in.
    limits: Option<SearchLimits>,
    /// The engine's run flag at that moment: `true` lets a search run.
    running: bool,
}

/// A test engine that records everything it is asked, and answers with the first `n` legal
/// moves (none when there are none), so every answer is known in advance.
#[derive(Default)]
struct SpyEngine {
    /// Every `get_moves_with_info` call.
    questions: Vec<Question>,
    /// What it reports during every search (none unless a test sets them).
    reports: Vec<SearchInfo>,
    /// Every `set_option` call.
    settings: Vec<(String, OptionValue)>,
    /// How many times `new_game` was called.
    new_games: usize,
    /// The run flag it hands out: `false` until somebody sets it.
    run_flag: Arc<AtomicBool>,
}

impl Engine for SpyEngine {
    /// `Spy`.
    fn name(&self) -> &str {
        "Spy"
    }

    /// A handle to its run flag.
    fn run_flag(&self) -> Arc<AtomicBool> {
        // another handle to the same bool, not a copy
        Arc::clone(&self.run_flag)
    }

    /// Two number settings, one of them with a space in its name, and an on/off one.
    fn options(&self) -> Vec<EngineOption> {
        vec![
            EngineOption {
                name: "Hash".to_string(),
                kind: OptionKind::Spin {
                    default: 16,
                    min: 1,
                    max: 1024,
                },
            },
            EngineOption {
                name: "Move Overhead".to_string(),
                kind: OptionKind::Spin {
                    default: 10,
                    min: 0,
                    max: 5000,
                },
            },
            EngineOption {
                name: "Fast".to_string(),
                kind: OptionKind::Check { default: false },
            },
        ]
    }

    /// Records the setting.
    fn set_option(&mut self, name: &str, value: OptionValue) {
        self.settings.push((name.to_string(), value));
    }

    /// Counts the call.
    fn new_game(&mut self) {
        self.new_games += 1;
    }

    /// Does nothing: the UCI layer passes its limits to `get_moves_with_info`.
    fn set_limits(&mut self, _limits: SearchLimits) {}

    /// Records the question, reports the scripted reports and answers with the first `n` legal
    /// moves.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        self.questions.push(Question {
            fen: pos.to_fen(),
            repetition: pos.is_threefold_repetition(),
            n,
            limits,
            running: self.run_flag.load(Ordering::Relaxed),
        });
        for info in &self.reports {
            report(info);
        }
        first_moves(pos, n)
    }

    /// Always 0: the UCI layer does not ask for evaluations.
    fn get_eval(&mut self, _pos: &Position) -> i32 {
        0
    }
}

/// The first `n` legal moves of `pos`, in move generation order.
fn first_moves(pos: &Position, n: usize) -> Vec<Move> {
    legal_moves(&mut pos.clone())
        .as_slice()
        .iter()
        .copied()
        .take(n)
        .collect()
}

/// The `bestmove` line that the spy engine's answer gives in the position `fen`.
fn bestmove_in(fen: &str) -> String {
    let pos = Position::from_fen(fen).expect("test FENs are valid");
    match first_moves(&pos, 1).first() {
        Some(mv) => format!("bestmove {mv}"),
        None => "bestmove 0000".to_string(),
    }
}

/// Runs `commands` through `uci::run` with `engine`. Returns the output lines and the engine,
/// with everything it recorded.
fn run_with(mut engine: SpyEngine, commands: &str) -> (Vec<String>, SpyEngine) {
    let mut output = Vec::new();
    uci::run(commands.as_bytes(), &mut output, &mut engine)
        .expect("reading and writing memory does not fail");
    let text = String::from_utf8(output).expect("the output is text");
    (text.lines().map(str::to_string).collect(), engine)
}

/// Runs `commands` through `uci::run` with a new spy engine. Returns the output lines and what
/// the engine was asked.
fn session(commands: &str) -> (Vec<String>, Vec<Question>) {
    let (lines, engine) = run_with(SpyEngine::default(), commands);
    (lines, engine.questions)
}

/// The position (as FEN) that the engine is asked about when `commands` are followed by `go`.
fn position_after(commands: &str) -> String {
    let (_, questions) = session(&format!("{commands}\ngo"));
    assert_eq!(questions.len(), 1, "{commands}: one go, one question");
    questions[0].fen.clone()
}

/// What the spy engine was asked to set by `commands`, and the output lines.
fn settings_after(commands: &str) -> (Vec<(String, OptionValue)>, Vec<String>) {
    let (lines, engine) = run_with(SpyEngine::default(), commands);
    (engine.settings, lines)
}

// 1. `uci`: the program's name with the engine's, the author, one `option` line per setting of
//    the engine, then the UCI layer's own setting `stop_search_flag` (off by default), then
//    `uciok`, which comes last because the GUI waits for it
#[test]
fn uci_gives_names_author_options_and_uciok() {
    let (lines, _) = session("uci");
    assert_eq!(
        lines,
        [
            format!("id name {} (Spy)", uci::NAME),
            "id author Binja".to_string(),
            "option name Hash type spin default 16 min 1 max 1024".to_string(),
            "option name Move Overhead type spin default 10 min 0 max 5000".to_string(),
            "option name Fast type check default false".to_string(),
            "option name stop_search_flag type check default false".to_string(),
            "uciok".to_string()
        ]
    );
}

// 2. `isready` answers `readyok`, also as the very first command
#[test]
fn isready_answers_readyok() {
    assert_eq!(session("isready").0, ["readyok"]);
    assert_eq!(
        session("uci\nisready").0.last().map(String::as_str),
        Some("readyok")
    );
}

// 3. `go` asks the engine for one move in the current position and answers `bestmove`; before
//    any `position`, the current position is the start position; the run flag is `true` when the
//    engine is asked (the spy's own flag starts at `false`, so the UCI layer set it)
#[test]
fn go_asks_for_one_move_and_answers_bestmove() {
    let (lines, questions) = session("go");
    assert_eq!(lines, [bestmove_in(START_FEN)]);
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].fen, START_FEN);
    assert_eq!(questions[0].n, 1);
    assert!(questions[0].running, "the run flag was false at the search");
}

// 4. `position startpos`, with and without moves
#[test]
fn position_startpos_with_and_without_moves() {
    assert_eq!(position_after("position startpos"), START_FEN);
    assert_eq!(position_after("position startpos moves"), START_FEN);
    assert_eq!(position_after("position startpos moves e2e4"), AFTER_E4);
    assert_eq!(
        position_after("position startpos moves e2e4 e7e5"),
        AFTER_E4_E5
    );
}

// 5. `position fen`: 6 fields, or 4 (the move counters then start at `0 1`), with and without
//    moves
#[test]
fn position_fen_with_and_without_moves() {
    assert_eq!(
        position_after(&format!("position fen {KIWIPETE}")),
        KIWIPETE
    );
    assert_eq!(
        position_after(
            "position fen r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq -"
        ),
        KIWIPETE
    );
    assert_eq!(
        position_after(&format!("position fen {KIWIPETE} moves e1g1 h3g2")),
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q2/PPPBBPpP/R4RK1 w kq - 0 2"
    );
}

// 6. special moves in the move list: castling on both sides, en passant, promotion and
//    under-promotion
#[test]
fn position_plays_special_moves() {
    let cases = [
        (
            "castling",
            "position fen r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1 moves e1g1 e8c8",
            "2kr3r/8/8/8/8/8/8/R4RK1 w - - 2 2",
        ),
        (
            "en passant",
            "position startpos moves e2e4 a7a6 e4e5 d7d5 e5d6",
            "rnbqkbnr/1pp1pppp/p2P4/8/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 3",
        ),
        (
            "promotion",
            "position fen k7/4P3/8/8/8/8/8/K7 w - - 0 1 moves e7e8q",
            "k3Q3/8/8/8/8/8/8/K7 b - - 0 1",
        ),
        (
            "under-promotion",
            "position fen k7/4P3/8/8/8/8/8/K7 w - - 0 1 moves e7e8n",
            "k3N3/8/8/8/8/8/8/K7 b - - 0 1",
        ),
    ];
    for (name, commands, fen) in cases {
        assert_eq!(position_after(commands), fen, "{name}");
    }
}

// 7. the moves are played, not replaced by a FEN of where they lead: after the knights go out and
//    come back twice, the engine sees a threefold repetition
#[test]
fn position_keeps_the_history_of_its_moves() {
    let (_, questions) =
        session("position startpos moves g1f3 g8f6 f3g1 f6g8 g1f3 g8f6 f3g1 f6g8\ngo");
    assert_eq!(
        questions[0].fen,
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 8 5"
    );
    assert!(questions[0].repetition);
}

// 8. a move that is not legal keeps the moves before it and drops the rest, with an
//    `info string`: a square off the board, the other side's move, a promotion letter on a move
//    that is no promotion, not a move at all
#[test]
fn an_illegal_move_keeps_the_moves_before_it() {
    for bad in ["e2e9", "e4e5", "e7e5q", "xyz"] {
        let (lines, questions) = session(&format!("position startpos moves e2e4 {bad} d7d5\ngo"));
        assert_eq!(questions[0].fen, AFTER_E4, "{bad}");
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("info string") && line.contains(bad)),
            "{bad}: {lines:?}"
        );
    }
}

// 9. a `position` that cannot be read keeps the old position, with an `info string`: an invalid
//    FEN, an empty one, neither `startpos` nor `fen`
#[test]
fn an_unreadable_position_keeps_the_old_one() {
    for bad in [
        "position fen not a fen",
        "position fen",
        "position fen moves e2e4",
        "position",
        "position somewhere",
    ] {
        let (lines, questions) = session(&format!("position startpos moves e2e4\n{bad}\ngo"));
        assert_eq!(questions[0].fen, AFTER_E4, "{bad}");
        assert!(
            lines.iter().any(|line| line.starts_with("info string")),
            "{bad}: {lines:?}"
        );
    }
}

// 10. `ucinewgame` goes back to the start position and tells the engine, once per `ucinewgame`
#[test]
fn ucinewgame_goes_back_to_the_start_position_and_tells_the_engine() {
    assert_eq!(
        position_after("position startpos moves e2e4\nucinewgame"),
        START_FEN
    );
    let (_, engine) = run_with(SpyEngine::default(), "ucinewgame\nisready\nucinewgame");
    assert_eq!(engine.new_games, 2);
    let (_, engine) = run_with(SpyEngine::default(), "position startpos\ngo");
    assert_eq!(engine.new_games, 0);
}

// 11. `go` passes the limits it gives, and `None` when it gives none, so the engine uses its own
//     (the defaults unless `set_limits` changed them); a limit without a number is skipped, and
//     so are the words `go` does not use
#[test]
fn go_passes_its_limits() {
    let only = |depth, nodes, time| Some(SearchLimits { depth, nodes, time });
    let ms = |ms| Some(Duration::from_millis(ms));
    let cases = [
        ("go", None),
        ("go infinite", None),
        ("go depth 5", only(Some(5), None, None)),
        ("go nodes 1000", only(None, Some(1000), None)),
        ("go movetime 500", only(None, None, ms(500))),
        ("go movetime 0", only(None, None, ms(0))),
        (
            "go depth 3 nodes 200 movetime 100",
            only(Some(3), Some(200), ms(100)),
        ),
        ("go depth", None),
        ("go depth x", None),
        ("go depth movetime 300", only(None, None, ms(300))),
        ("go ponder depth 2", only(Some(2), None, None)),
        (
            "go searchmoves e2e4 d2d4 depth 2",
            only(Some(2), None, None),
        ),
    ];
    for (command, limits) in cases {
        let (lines, questions) = session(command);
        assert_eq!(questions.len(), 1, "{command}");
        assert_eq!(questions[0].limits, limits, "{command}");
        assert_eq!(questions[0].n, 1, "{command}");
        assert_eq!(lines, [bestmove_in(START_FEN)], "{command}");
    }
}

// 12. `go` with clock times, what lichess-bot sends, still answers with a move, and the numbers
//     after them are not mistaken for anything else
#[test]
fn go_with_clock_times_answers_with_a_move() {
    let (lines, _) = session("go wtime 60000 btime 60000 winc 1000 binc 1000 movestogo 40");
    assert_eq!(lines, [bestmove_in(START_FEN)]);
    let (_, questions) = session("go wtime -100 btime 5000 depth 1");
    assert_eq!(questions[0].limits.and_then(|limits| limits.depth), Some(1));
}

// 13. no legal move: `bestmove 0000`, after a checkmate and in a stalemate
#[test]
fn no_legal_move_answers_bestmove_0000() {
    for commands in [
        "position startpos moves f2f3 e7e5 g2g4 d8h4",
        "position fen 7k/5Q2/6K1/8/8/8/8/8 b - - 0 1",
    ] {
        let (lines, _) = session(&format!("{commands}\ngo"));
        assert_eq!(lines, ["bestmove 0000"], "{commands}");
    }
}

// 14. spaces, tabs, Windows line endings and empty lines do not matter
#[test]
fn whitespace_and_line_endings_do_not_matter() {
    let (lines, questions) = session("  position \t startpos   moves  e2e4  \r\n\n\r\n   \ngo\r\n");
    assert_eq!(questions[0].fen, AFTER_E4);
    assert_eq!(lines, [bestmove_in(AFTER_E4)]);
}

// 15. unknown commands give no answer, and unknown words before a command are skipped (the UCI
//     spec's own example: `joho debug on` is `debug on`); a command's arguments are never taken
//     for a command (`setoption name isready` is about an option called isready); commands with
//     nothing to do yet give no answer; `stop` when nothing is searching says so
#[test]
fn unknown_words_and_commands_are_skipped() {
    assert_eq!(session("hello\nfoo bar\n42").0, Vec::<String>::new());
    assert_eq!(session("joho isready").0, ["readyok"]);
    let (lines, _) = session("setoption name isready value 1");
    assert!(!lines.contains(&"readyok".to_string()), "{lines:?}");
    for quiet in ["debug on", "register later", "ponderhit"] {
        assert_eq!(session(quiet).0, Vec::<String>::new(), "{quiet}");
    }
    assert_eq!(session("stop").0, ["info string no search is running"]);
}

// 16. `quit` ends the session: nothing after it is answered
#[test]
fn quit_ends_the_session() {
    let (lines, questions) = session("isready\nquit\nisready\ngo");
    assert_eq!(lines, ["readyok"]);
    assert!(questions.is_empty());
}

// 17. `setoption` passes the value to the engine, under the name the engine gave the setting:
//     a number setting, the name in another case, a name with a space, an on/off setting in
//     either case; the answer is silence
#[test]
fn setoption_passes_checked_values() {
    let cases = [
        (
            "setoption name Hash value 64",
            "Hash",
            OptionValue::Spin(64),
        ),
        ("setoption name hash value 1", "Hash", OptionValue::Spin(1)),
        (
            "setoption name HASH value 1024",
            "Hash",
            OptionValue::Spin(1024),
        ),
        (
            "setoption name Move Overhead value 30",
            "Move Overhead",
            OptionValue::Spin(30),
        ),
        (
            "setoption name Fast value true",
            "Fast",
            OptionValue::Check(true),
        ),
        (
            "setoption name fast value FALSE",
            "Fast",
            OptionValue::Check(false),
        ),
    ];
    for (command, name, value) in cases {
        let (settings, lines) = settings_after(command);
        assert_eq!(settings, [(name.to_string(), value)], "{command}");
        assert!(lines.is_empty(), "{command}: {lines:?}");
    }
}

// 18. `setoption` with anything that does not fit changes nothing and answers an `info string`:
//     an unknown name, no name, no value, a value that is not a number or is out of range, an
//     on/off value that is neither true nor false
#[test]
fn setoption_rejects_what_does_not_fit() {
    for bad in [
        "setoption name Threads value 4",
        "setoption",
        "setoption name",
        "setoption name Hash",
        "setoption name Hash value",
        "setoption name Hash value big",
        "setoption name Hash value 0",
        "setoption name Hash value 1025",
        "setoption name Hash value 12.5",
        "setoption name Fast value maybe",
    ] {
        let (settings, lines) = settings_after(bad);
        assert!(settings.is_empty(), "{bad}: {settings:?}");
        assert!(
            lines.len() == 1 && lines[0].starts_with("info string"),
            "{bad}: {lines:?}"
        );
    }
}

// 19. what the engine reports while it searches comes out as `info` lines, in order and before
//     `bestmove`: a score in centipawns, a mate for and against the side to move, a report
//     without a line
#[test]
fn reports_come_out_as_info_lines_before_bestmove() {
    let b1a3 = Move::new(1, 16, QUIET);
    let b8a6 = Move::new(57, 40, QUIET);
    let engine = SpyEngine {
        reports: vec![
            SearchInfo {
                depth: 1,
                score: Score::Centipawns(20),
                nodes: 20,
                pv: vec![b1a3],
            },
            SearchInfo {
                depth: 2,
                score: Score::Mate(3),
                nodes: 400,
                pv: vec![b1a3, b8a6],
            },
            SearchInfo {
                depth: 3,
                score: Score::Mate(-2),
                nodes: 9000,
                pv: Vec::new(),
            },
        ],
        ..SpyEngine::default()
    };
    let (lines, _) = run_with(engine, "go");
    assert_eq!(
        lines,
        [
            "info depth 1 score cp 20 nodes 20 pv b1a3".to_string(),
            "info depth 2 score mate 3 nodes 400 pv b1a3 b8a6".to_string(),
            "info depth 3 score mate -2 nodes 9000".to_string(),
            bestmove_in(START_FEN)
        ]
    );
}

// 20. `run` takes an engine picked while the program runs, behind `Box<dyn Engine>`: the way the
//     binary holds the engine named on its command line
#[test]
fn runs_an_engine_picked_at_runtime() {
    let mut engine: Box<dyn Engine> = Box::new(SpyEngine::default());
    let mut output = Vec::new();
    uci::run("uci\ngo".as_bytes(), &mut output, engine.as_mut())
        .expect("reading and writing memory does not fail");
    let text = String::from_utf8(output).expect("the output is text");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines.first().copied(),
        Some(format!("id name {} (Spy)", uci::NAME).as_str())
    );
    assert_eq!(lines.last().copied(), Some(bestmove_in(START_FEN).as_str()));
}

// 21. `stop_search_flag` is the UCI layer's own setting: setting it (name and value in any case) is
//     answered with silence and never reaches the engine, and a value that is neither true nor
//     false, or none, answers an `info string`
#[test]
fn stop_search_flag_is_set_in_the_uci_layer_not_in_the_engine() {
    for good in [
        "setoption name stop_search_flag value true",
        "setoption name stop_search_flag value false",
        "setoption name STOP_SEARCH_FLAG value TRUE",
    ] {
        let (settings, lines) = settings_after(good);
        assert!(settings.is_empty(), "{good}: {settings:?}");
        assert!(lines.is_empty(), "{good}: {lines:?}");
    }
    for bad in [
        "setoption name stop_search_flag",
        "setoption name stop_search_flag value",
        "setoption name stop_search_flag value maybe",
        "setoption name stop_search_flag value 1",
    ] {
        let (settings, lines) = settings_after(bad);
        assert!(settings.is_empty(), "{bad}: {settings:?}");
        assert!(
            lines.len() == 1 && lines[0].starts_with("info string"),
            "{bad}: {lines:?}"
        );
    }
}
