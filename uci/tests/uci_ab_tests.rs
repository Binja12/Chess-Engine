//! # UCI binary with Engine A (CE-14)
//!
//! **What is tested.** The compiled `uci` binary started as `uci ab`, with Engine A (the
//! alpha-beta engine) behind it, talked to through pipes the way a GUI does. An answer that never
//! comes makes these tests fail after `TIMEOUT` instead of hanging, and the process is ended when
//! a test fails.
//! - `uci ab` answers `uci` with an `id name` that is not the random engine's, and `uciok`;
//! - `go depth 3` ends with a legal `bestmove`, the last `info` line before it says `depth 3`,
//!   and that line's moves start with the `bestmove`;
//! - `go movetime 300` answers within 400 ms with a legal `bestmove`, on several positions;
//! - `stop` ends a search that would not end by itself soon: a legal `bestmove` within 1 s of the
//!   `stop`, and the next `go` searches again;
//! - `go` with the chess clock answers when the move's time on the clock is over
//!   (`remaining / 10 - increment - 50 ms`): with 30 s and no increment, at about 2.95 s and at
//!   most 3.1 s;
//! - `go nodes 5000` ends by itself within 2 s with a legal `bestmove`, and no `info` line says
//!   more than 5000 nodes; `go depth 2 nodes 1000000` ends at depth 2; `go nodes 2000` twice in
//!   the same position gives the same `bestmove` and the same last `info` line (depth, nodes,
//!   moves);
//! - a `stop` that comes right behind its `go` is not missed: `go depth 60` and `stop` sent back
//!   to back answer with one legal `bestmove` within 2 s, 20 times in a row, on several positions;
//! - a clock that leaves no time for the move (the rule gives zero) still gets a legal `bestmove`,
//!   within 1 s, 10 times in a row;
//! - after a search that was stopped that early, or had no time, the next `go` searches normally.
//!
//! **Timing.** These tests measure real time, from just before a command is written to the
//! binary until its answer has been read.
//!
//! Run only these tests with `cargo test -p uci --test uci_ab_tests`.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use board::movegen::legal_moves;
use board::position::{Position, START_FEN};

/// How long a test waits for an answer, or for the process to end, before it fails.
const TIMEOUT: Duration = Duration::from_secs(10);

/// How much after its time a search may answer (the Jira margin: 1000 ms within 1.1 s).
const LATE: Duration = Duration::from_millis(100);

/// How long after a `stop` the `bestmove` may take.
const STOPS_WITHIN: Duration = Duration::from_secs(1);

/// How long after a `go` with a `stop` right behind it the `bestmove` may take.
const EARLY_STOP_WITHIN: Duration = Duration::from_secs(2);

/// How long after a `go` whose clock leaves no time for the move the `bestmove` may take.
const NO_TIME_WITHIN: Duration = Duration::from_secs(1);

/// A `go` with a clock that leaves no time for the move, for either side: 5000 / 10 - 1000 - 50
/// is below zero, so the move's time is zero.
const GO_WITHOUT_TIME: &str = "go wtime 5000 btime 5000 winc 1000 binc 1000";

/// Kiwipete (perft position 2): a busy middlegame position, 48 legal moves.
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// Perft position 3: a rook endgame with few pieces, 14 legal moves.
const ENDGAME: &str = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";

/// Black has a single legal move, h8h7: the g1 rook covers the whole g-file.
const ONE_LEGAL_MOVE: &str = "7k/8/5K2/8/8/8/8/6R1 b - - 0 1";

/// White is in check from the e7 rook, and can block with the bishop or the knight, or step aside.
const IN_CHECK: &str = "4k3/4r3/8/8/8/2N5/3P1P2/R3KB2 w - - 0 1";

/// The position after 1. e4, Black to move.
const AFTER_E4: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";

/// The positions the timed searches run on.
const POSITIONS: [&str; 6] = [
    START_FEN,
    KIWIPETE,
    ENDGAME,
    ONE_LEGAL_MOVE,
    IN_CHECK,
    AFTER_E4,
];

/// The `uci` binary, running: its input, and its output lines as they arrive (a thread reads
/// them, so that waiting for one can time out).
struct EngineProcess {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl EngineProcess {
    /// Starts the binary as `uci ab`, with piped input and output.
    fn start_ab() -> EngineProcess {
        let mut child = Command::new(env!("CARGO_BIN_EXE_uci"))
            .arg("ab")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the uci binary starts");
        let output = child.stdout.take().expect("stdout is piped");
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let input = child.stdin.take();
        EngineProcess {
            child,
            input,
            lines,
        }
    }

    /// Starts the binary as `uci ab` and sets up the position `fen`, waiting until the binary is
    /// ready: its start-up is not part of the times measured afterwards.
    fn start_ab_in(fen: &str) -> EngineProcess {
        let mut engine = EngineProcess::start_ab();
        engine.send(&format!("position fen {fen}"));
        engine.send("isready");
        engine.read_until("readyok");
        engine
    }

    /// Sends one command line.
    fn send(&mut self, command: &str) {
        let input = self.input.as_mut().expect("the input is still open");
        writeln!(input, "{command}").expect("the engine reads its input");
        input.flush().expect("the engine reads its input");
    }

    /// Reads output lines until one starts with `prefix`, and returns them all. Fails after
    /// `TIMEOUT`, or when the engine closes its output first.
    fn read_until(&self, prefix: &str) -> Vec<String> {
        let deadline = Instant::now() + TIMEOUT;
        let mut lines = Vec::new();
        loop {
            match self
                .lines
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    let done = line.starts_with(prefix);
                    lines.push(line);
                    if done {
                        return lines;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    panic!("no line starting with {prefix:?} within {TIMEOUT:?}, got {lines:?}")
                }
                Err(RecvTimeoutError::Disconnected) => panic!(
                    "the engine closed its output before a line starting with {prefix:?}, got \
                     {lines:?}"
                ),
            }
        }
    }

    /// Sends `command`, sends nothing more, and waits for the `bestmove`. Returns the lines up to
    /// it, and the time from just before the command was sent until the `bestmove` arrived.
    fn until_bestmove(&mut self, command: &str) -> (Vec<String>, Duration) {
        let started = Instant::now();
        self.send(command);
        let lines = self.read_until("bestmove");
        (lines, started.elapsed())
    }

    /// Sends `go` and `stop` back to back, with nothing between the two lines, and waits for the
    /// `bestmove`. Returns the lines up to it, and the time from just before the two lines were
    /// sent until the `bestmove` arrived.
    fn until_bestmove_stopped_at_once(&mut self, go: &str) -> (Vec<String>, Duration) {
        let started = Instant::now();
        let input = self.input.as_mut().expect("the input is still open");
        write!(input, "{go}\nstop\n").expect("the engine reads its input");
        input.flush().expect("the engine reads its input");
        let lines = self.read_until("bestmove");
        (lines, started.elapsed())
    }

    /// Sends `isready` and waits for `readyok`. Fails when a `bestmove` line comes before it:
    /// the search that just answered must not answer twice. `context` names the search in the
    /// failure message.
    fn no_second_bestmove(&mut self, context: &str) {
        self.send("isready");
        let after = self.read_until("readyok");
        assert_eq!(
            bestmoves(&after),
            0,
            "{context}: a second bestmove: {after:?}"
        );
    }

    /// Sends `quit` and waits for the process to end, which must be successfully. Fails after
    /// `TIMEOUT`.
    fn quit(&mut self) {
        self.send("quit");
        assert!(
            self.wait().success(),
            "the process did not end successfully"
        );
    }

    /// Waits for the process to end and returns how it ended. Fails after `TIMEOUT`.
    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self
                .child
                .try_wait()
                .expect("the process can be waited for")
            {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "the engine did not end within {TIMEOUT:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Ends the process if a test failed before it ended by itself.
impl Drop for EngineProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The legal moves of the position `fen` as UCI text, from the board crate.
fn legal_in(fen: &str) -> Vec<String> {
    let mut pos = Position::from_fen(fen).expect("test FENs are valid");
    legal_moves(&mut pos)
        .as_slice()
        .iter()
        .map(|mv| mv.to_string())
        .collect()
}

/// How many of `lines` are `bestmove` lines.
fn bestmoves(lines: &[String]) -> usize {
    lines
        .iter()
        .filter(|line| line.starts_with("bestmove"))
        .count()
}

/// The move of the `bestmove` line that ends `lines`. Fails unless that is the only `bestmove`
/// line and its move is legal in the position `fen`. `context` names the command in the failure
/// message.
fn legal_bestmove(lines: &[String], fen: &str, context: &str) -> String {
    assert_eq!(bestmoves(lines), 1, "{context}, in {fen}: {lines:?}");
    let played = lines
        .last()
        .and_then(|line| line.strip_prefix("bestmove "))
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("{context}, in {fen}: the last line is no bestmove: {lines:?}"));
    assert!(
        legal_in(fen).iter().any(|mv| mv == played),
        "{context}: bestmove {played} is not a legal move in {fen}"
    );
    played.to_string()
}

/// The last `info depth` line among `lines`. Fails when there is none.
fn last_info<'a>(lines: &'a [String], context: &str) -> &'a str {
    lines
        .iter()
        .rev()
        .find(|line| line.starts_with("info depth "))
        .unwrap_or_else(|| panic!("{context}: no info line in {lines:?}"))
}

/// The number that follows the word `key` (e.g. `nodes`) in the `info` line `info`. Fails when
/// the line has no such word, or no number after it. `context` names the command in the failure
/// message.
fn number_after(info: &str, key: &str, context: &str) -> u64 {
    let mut words = info.split_whitespace().skip_while(|word| *word != key);
    words
        .nth(1)
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("{context}: no number after {key:?} in {info:?}"))
}

/// The moves of the `info` line `info`: the words after `pv`, none when it has no `pv`.
fn moves_of(info: &str) -> Vec<&str> {
    info.split_whitespace()
        .skip_while(|word| *word != "pv")
        .skip(1)
        .collect()
}

// 1. `uci ab` answers `uci` with an `id name` line that is not the random engine's, and ends its
//    answer with `uciok`; `isready` is answered, and `quit` ends the process successfully
#[test]
fn uci_ab_introduces_itself() {
    let mut engine = EngineProcess::start_ab();
    engine.send("uci");
    let hello = engine.read_until("uciok");
    let names: Vec<&String> = hello
        .iter()
        .filter(|line| line.starts_with("id name "))
        .collect();
    assert_eq!(names.len(), 1, "{hello:?}");
    assert!(
        names[0].starts_with(&format!("id name {}", uci::NAME)) && !names[0].contains("Random"),
        "{hello:?}"
    );
    assert_eq!(hello.last().map(String::as_str), Some("uciok"), "{hello:?}");

    engine.send("isready");
    engine.read_until("readyok");
    engine.quit();
}

// 2. `go depth 3` from the start position ends with a legal `bestmove`; the last `info` line
//    before it says `depth 3`, and its moves start with the `bestmove`
#[test]
fn go_depth_3_searches_three_half_moves() {
    let mut engine = EngineProcess::start_ab();
    engine.send("position startpos");
    let (answer, _) = engine.until_bestmove("go depth 3");
    let played = legal_bestmove(&answer, START_FEN, "go depth 3");
    let info = last_info(&answer, "go depth 3");
    assert!(info.starts_with("info depth 3 "), "{answer:?}");
    let line: Vec<&str> = info
        .split_whitespace()
        .skip_while(|word| *word != "pv")
        .skip(1)
        .collect();
    assert_eq!(line.first().copied(), Some(played.as_str()), "{answer:?}");
    engine.quit();
}

// 3. `go depth N` searches N half-moves for other depths and positions too: the last `info` line
//    says `depth N`, and the `bestmove` is legal
#[test]
fn go_depth_n_ends_with_an_info_line_of_that_depth() {
    for fen in [KIWIPETE, ONE_LEGAL_MOVE, IN_CHECK] {
        let mut engine = EngineProcess::start_ab_in(fen);
        for depth in [1, 2, 3] {
            let command = format!("go depth {depth}");
            let (answer, _) = engine.until_bestmove(&command);
            legal_bestmove(&answer, fen, &command);
            let info = last_info(&answer, &command);
            assert!(
                info.starts_with(&format!("info depth {depth} ")),
                "{command}, in {fen}: {answer:?}"
            );
        }
        engine.quit();
    }
}

// 4. `go movetime 300` answers within 400 ms with a legal `bestmove`, on every kind of position
#[test]
fn go_movetime_answers_in_time() {
    let movetime = Duration::from_millis(300);
    for fen in POSITIONS {
        let mut engine = EngineProcess::start_ab_in(fen);
        let (answer, elapsed) = engine.until_bestmove("go movetime 300");
        legal_bestmove(&answer, fen, "go movetime 300");
        assert!(
            elapsed <= movetime + LATE,
            "go movetime 300 answered after {elapsed:?}, in {fen}"
        );
        engine.quit();
    }
}

// 5. `go movetime` again and again in one session, the game going on: each `go` answers within
//    100 ms of its movetime with a legal `bestmove` for the position it was asked about
#[test]
fn go_movetime_answers_in_time_move_after_move() {
    let movetime = Duration::from_millis(150);
    let mut engine = EngineProcess::start_ab();
    let mut pos = Position::from_fen(START_FEN).expect("the FEN is valid");
    let mut played: Vec<String> = Vec::new();
    for _ in 0..6 {
        let fen = pos.to_fen();
        if played.is_empty() {
            engine.send("position startpos");
        } else {
            engine.send(&format!("position startpos moves {}", played.join(" ")));
        }
        engine.send("isready");
        engine.read_until("readyok");
        let (answer, elapsed) = engine.until_bestmove("go movetime 150");
        let text = legal_bestmove(&answer, &fen, "go movetime 150");
        assert!(
            elapsed <= movetime + LATE,
            "go movetime 150 answered after {elapsed:?}, in {fen}"
        );
        let mv = legal_moves(&mut pos)
            .as_slice()
            .iter()
            .copied()
            .find(|mv| mv.to_string() == text)
            .expect("the bestmove is legal");
        pos.make_move(mv);
        played.push(text);
    }
    engine.quit();
}

// 6. `stop` ends a running search: `go depth 60` is still searching after 100 ms (`isready` is
//    answered without a `bestmove`), and after `stop` a legal `bestmove` comes within 1 s
#[test]
fn stop_ends_a_running_search_with_a_legal_bestmove() {
    for fen in [START_FEN, KIWIPETE, ENDGAME] {
        let mut engine = EngineProcess::start_ab_in(fen);
        engine.send("go depth 60");
        thread::sleep(Duration::from_millis(100));
        engine.send("isready");
        let before = engine.read_until("readyok");
        assert_eq!(
            bestmoves(&before),
            0,
            "go depth 60 ended by itself within 100 ms, in {fen}: {before:?}"
        );
        let (answer, elapsed) = engine.until_bestmove("stop");
        legal_bestmove(&answer, fen, "stop after go depth 60");
        assert!(
            elapsed <= STOPS_WITHIN,
            "the bestmove came {elapsed:?} after stop, in {fen}"
        );
        engine.quit();
    }
}

// 7. after a search that `stop` ended, the next `go` searches again: `go depth 2` ends by itself
//    with an `info` line of depth 2 and a legal `bestmove`
#[test]
fn a_new_search_runs_after_a_stopped_one() {
    let mut engine = EngineProcess::start_ab_in(KIWIPETE);
    engine.send("go depth 60");
    thread::sleep(Duration::from_millis(100));
    let (answer, _) = engine.until_bestmove("stop");
    legal_bestmove(&answer, KIWIPETE, "stop after go depth 60");

    let (answer, _) = engine.until_bestmove("go depth 2");
    legal_bestmove(&answer, KIWIPETE, "go depth 2 after a stop");
    let info = last_info(&answer, "go depth 2 after a stop");
    assert!(info.starts_with("info depth 2 "), "{answer:?}");
    engine.quit();
}

// 8. `go` with 30 s on both clocks and no increment: the move's time is 30000 / 10 - 0 - 50 =
//    2950 ms. The legal `bestmove` comes at most 3.1 s after the `go`, and not before 90% of
//    the move's time (the start position has plenty to search)
#[test]
fn go_with_the_clock_answers_when_the_moves_time_is_over() {
    let command = "go wtime 30000 btime 30000 winc 0 binc 0";
    let budget = Duration::from_millis(2950);
    let mut engine = EngineProcess::start_ab_in(START_FEN);
    let (answer, elapsed) = engine.until_bestmove(command);
    legal_bestmove(&answer, START_FEN, command);
    assert!(
        elapsed <= Duration::from_millis(3100),
        "{command} answered after {elapsed:?}"
    );
    assert!(
        elapsed * 10 >= budget * 9,
        "{command} answered after {elapsed:?}, before 90% of the move's time of {budget:?}"
    );
    engine.quit();
}

// 9. `go nodes 5000` ends by itself, on every kind of position: a legal `bestmove` within 2 s,
//    at least one `info` line before it, and no `info` line that says more than 5000 nodes
#[test]
fn go_nodes_ends_by_itself_within_its_nodes() {
    for fen in POSITIONS {
        let mut engine = EngineProcess::start_ab_in(fen);
        let (answer, elapsed) = engine.until_bestmove("go nodes 5000");
        legal_bestmove(&answer, fen, "go nodes 5000");
        assert!(
            elapsed <= Duration::from_secs(2),
            "go nodes 5000 answered after {elapsed:?}, in {fen}"
        );
        let counts: Vec<u64> = answer
            .iter()
            .filter(|line| line.starts_with("info depth "))
            .map(|line| number_after(line, "nodes", "go nodes 5000"))
            .collect();
        assert!(
            !counts.is_empty(),
            "go nodes 5000, in {fen}: no info line in {answer:?}"
        );
        assert!(
            counts.iter().all(|&count| count <= 5000),
            "go nodes 5000, in {fen}: the info lines say {counts:?} nodes: {answer:?}"
        );
        engine.quit();
    }
}

// 10. `go depth 2 nodes 1000000`: the depth is done long before the nodes, so the last `info`
//     line says `depth 2`, and the `bestmove` is legal
#[test]
fn go_depth_and_nodes_ends_at_the_depth_when_it_comes_first() {
    let command = "go depth 2 nodes 1000000";
    for fen in [START_FEN, KIWIPETE, ENDGAME, IN_CHECK] {
        let mut engine = EngineProcess::start_ab_in(fen);
        let (answer, _) = engine.until_bestmove(command);
        legal_bestmove(&answer, fen, command);
        let info = last_info(&answer, command);
        assert!(
            info.starts_with("info depth 2 "),
            "{command}, in {fen}: {answer:?}"
        );
        engine.quit();
    }
}

// 11. `go nodes 2000` twice in the same position gives the same answer: the same `bestmove`, and
//     a last `info` line with the same depth, the same nodes and the same moves
#[test]
fn go_nodes_twice_gives_the_same_answer() {
    let command = "go nodes 2000";
    for fen in [START_FEN, KIWIPETE, ENDGAME] {
        let mut engine = EngineProcess::start_ab_in(fen);
        let (first, _) = engine.until_bestmove(command);
        let (second, _) = engine.until_bestmove(command);
        assert_eq!(
            legal_bestmove(&first, fen, command),
            legal_bestmove(&second, fen, command),
            "{command} twice, in {fen}: the bestmoves"
        );
        let first_info = last_info(&first, command);
        let second_info = last_info(&second, command);
        assert_eq!(
            number_after(first_info, "depth", command),
            number_after(second_info, "depth", command),
            "{command} twice, in {fen}: the depths of {first_info:?} and {second_info:?}"
        );
        assert_eq!(
            number_after(first_info, "nodes", command),
            number_after(second_info, "nodes", command),
            "{command} twice, in {fen}: the nodes of {first_info:?} and {second_info:?}"
        );
        assert_eq!(
            moves_of(first_info),
            moves_of(second_info),
            "{command} twice, in {fen}: the moves of {first_info:?} and {second_info:?}"
        );
        engine.quit();
    }
}

// 12. a `stop` right behind its `go` is not missed: `go depth 60` and `stop` sent back to back
//     answer with a legal `bestmove` within 2 s, and only one, 20 times in a row in one process,
//     on every kind of position
#[test]
fn a_stop_right_behind_its_go_ends_the_search() {
    let context = "go depth 60 with stop right behind it";
    for fen in POSITIONS {
        let mut engine = EngineProcess::start_ab_in(fen);
        for round in 1..=20 {
            let (answer, elapsed) = engine.until_bestmove_stopped_at_once("go depth 60");
            legal_bestmove(&answer, fen, context);
            assert!(
                elapsed <= EARLY_STOP_WITHIN,
                "{context}, round {round}: the bestmove came after {elapsed:?}, in {fen}"
            );
            engine.no_second_bestmove(&format!("{context}, round {round}, in {fen}"));
        }
        engine.quit();
    }
}

// 13. a clock that leaves no time for the move: with 5 s and an increment of 1 s the move's time
//     is 5000 / 10 - 1000 - 50, below zero, so zero. The `go` still answers with a legal
//     `bestmove`, and only one, within 1 s, 10 times in a row in one process, with White and with
//     Black to move
#[test]
fn go_with_a_clock_that_leaves_no_time_still_answers() {
    for fen in POSITIONS {
        let mut engine = EngineProcess::start_ab_in(fen);
        for round in 1..=10 {
            let (answer, elapsed) = engine.until_bestmove(GO_WITHOUT_TIME);
            legal_bestmove(&answer, fen, GO_WITHOUT_TIME);
            assert!(
                elapsed <= NO_TIME_WITHIN,
                "{GO_WITHOUT_TIME}, round {round}: the bestmove came after {elapsed:?}, in {fen}"
            );
            engine.no_second_bestmove(&format!("{GO_WITHOUT_TIME}, round {round}, in {fen}"));
        }
        engine.quit();
    }
}

// 14. after a search stopped right behind its `go`, the next `go` searches normally: `go depth 2`
//     ends by itself with a last `info` line of depth 2 and a legal `bestmove`, each time
#[test]
fn a_new_search_runs_after_a_stop_right_behind_its_go() {
    let context = "go depth 2 after a stop right behind a go";
    for fen in [START_FEN, KIWIPETE, ENDGAME] {
        let mut engine = EngineProcess::start_ab_in(fen);
        for _ in 0..5 {
            let (answer, _) = engine.until_bestmove_stopped_at_once("go depth 60");
            legal_bestmove(&answer, fen, "go depth 60 with stop right behind it");

            let (answer, _) = engine.until_bestmove("go depth 2");
            legal_bestmove(&answer, fen, context);
            let info = last_info(&answer, context);
            assert!(
                info.starts_with("info depth 2 "),
                "{context}, in {fen}: {answer:?}"
            );
        }
        engine.quit();
    }
}

// 15. after a `go` whose clock left no time, the next `go` searches normally: `go depth 2` ends
//     by itself with a last `info` line of depth 2 and a legal `bestmove`, each time
#[test]
fn a_new_search_runs_after_a_go_without_time() {
    let context = "go depth 2 after a go without time";
    for fen in [START_FEN, KIWIPETE, AFTER_E4] {
        let mut engine = EngineProcess::start_ab_in(fen);
        for _ in 0..5 {
            let (answer, _) = engine.until_bestmove(GO_WITHOUT_TIME);
            legal_bestmove(&answer, fen, GO_WITHOUT_TIME);

            let (answer, _) = engine.until_bestmove("go depth 2");
            legal_bestmove(&answer, fen, context);
            let info = last_info(&answer, context);
            assert!(
                info.starts_with("info depth 2 "),
                "{context}, in {fen}: {answer:?}"
            );
        }
        engine.quit();
    }
}
