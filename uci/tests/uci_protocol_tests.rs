//! # UCI protocol (CE-10, subtask CE-91)
//!
//! **What is tested.** `uci::run`, fed commands as text the way a GUI sends them, with a spy
//! engine that records what it is asked:
//! - `uci` answers with the engine's name and author, then `uciok`; `isready` with `readyok`;
//! - `position startpos` and `position fen` (6 or 4 fields), with or without `moves`, give the
//!   engine exactly that position, special moves included (castling, en passant, promotion,
//!   under-promotion); the moves are played, so the position carries their history (a
//!   repetition shows);
//! - a move that is not legal keeps the moves before it and drops the rest, and an unreadable
//!   `position` keeps the old position, both with an `info string`; `ucinewgame` goes back to
//!   the start position;
//! - `go` asks for one move and answers `bestmove`: with the limits it gives (depth, nodes,
//!   movetime), or `None` when it gives none so the engine uses its own; words it does not use
//!   are skipped; `bestmove 0000` when there is no legal move;
//! - spaces, tabs, Windows line endings and empty lines do not matter; unknown commands and words
//!   are skipped, as the UCI spec asks; `quit` ends the session.
//!
//! Every expected position was computed with the board crate and checked with the `chess` crate
//! before this file was written.
//!
//! Run only these tests with `cargo test -p uci --test uci_protocol_tests`.

use std::time::Duration;

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::{Engine, SearchLimits};

/// Kiwipete (perft position 2): a busy middlegame position.
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// The position after 1. e4, Black to move.
const AFTER_E4: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";

/// The position after 1. e4 e5, White to move.
const AFTER_E4_E5: &str = "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2";

/// What the spy engine was asked in one `get_moves` call.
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
}

/// A test engine that records every question and answers with the first `n` legal moves (none
/// when there are none), so every answer is known in advance.
#[derive(Default)]
struct SpyEngine {
    questions: Vec<Question>,
}

impl Engine for SpyEngine {
    /// Does nothing: the UCI layer passes its limits to `get_moves`.
    fn set_limits(&mut self, _limits: SearchLimits) {}

    /// Records the question and answers with the first `n` legal moves.
    fn get_moves(&mut self, pos: &Position, n: usize, limits: Option<SearchLimits>) -> Vec<Move> {
        self.questions.push(Question {
            fen: pos.to_fen(),
            repetition: pos.is_threefold_repetition(),
            n,
            limits,
        });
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

/// Runs `commands` through `uci::run` with a new spy engine. Returns the output lines and what
/// the engine was asked.
fn session(commands: &str) -> (Vec<String>, Vec<Question>) {
    let mut output = Vec::new();
    let mut engine = SpyEngine::default();
    uci::run(commands.as_bytes(), &mut output, &mut engine)
        .expect("reading and writing memory does not fail");
    let text = String::from_utf8(output).expect("the output is text");
    (text.lines().map(str::to_string).collect(), engine.questions)
}

/// The position (as FEN) that the engine is asked about when `commands` are followed by `go`.
fn position_after(commands: &str) -> String {
    let (_, questions) = session(&format!("{commands}\ngo"));
    assert_eq!(questions.len(), 1, "{commands}: one go, one question");
    questions[0].fen.clone()
}

// 1. `uci`: the engine's name and author, then `uciok`, which comes last because the GUI waits
//    for it
#[test]
fn uci_gives_name_author_and_uciok() {
    let (lines, _) = session("uci");
    assert_eq!(
        lines,
        [
            format!("id name {}", uci::NAME),
            "id author Binja".to_string(),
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
//    any `position`, the current position is the start position
#[test]
fn go_asks_for_one_move_and_answers_bestmove() {
    let (lines, questions) = session("go");
    assert_eq!(lines, [bestmove_in(START_FEN)]);
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].fen, START_FEN);
    assert_eq!(questions[0].n, 1);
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

// 10. `ucinewgame` goes back to the start position
#[test]
fn ucinewgame_goes_back_to_the_start_position() {
    assert_eq!(
        position_after("position startpos moves e2e4\nucinewgame"),
        START_FEN
    );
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
//     for a command (`setoption name isready`); commands with nothing to do yet give no answer
#[test]
fn unknown_words_and_commands_are_skipped() {
    assert_eq!(session("hello\nfoo bar\n42").0, Vec::<String>::new());
    assert_eq!(session("joho isready").0, ["readyok"]);
    for quiet in [
        "setoption name isready value 1",
        "debug on",
        "register later",
        "ponderhit",
        "stop",
    ] {
        assert_eq!(session(quiet).0, Vec::<String>::new(), "{quiet}");
    }
}

// 16. `quit` ends the session: nothing after it is answered
#[test]
fn quit_ends_the_session() {
    let (lines, questions) = session("isready\nquit\nisready\ngo");
    assert_eq!(lines, ["readyok"]);
    assert!(questions.is_empty());
}
