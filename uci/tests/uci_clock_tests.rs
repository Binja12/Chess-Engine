//! # `go` with clock times (CE-14, subtask "Clock times")
//!
//! **What is tested.** `uci::run` with a slow engine, one that searches until its run flag goes
//! to `false` (or until the time limit it was given), sent `go` lines that carry the chess clock
//! (`wtime`, `btime`, `winc`, `binc`). The time for one move, "the budget", is
//! `remaining / 10 - increment - 50 ms` for the side to move, and zero when that is not above zero.
//! - a `go` with the clock of the side to move ends by itself when the budget is over, without a
//!   `stop`: not clearly before the budget, not long after it, with one `bestmove`, a legal move;
//! - the side to move decides which clock and which increment count: the other side's numbers do
//!   not matter;
//! - the increment of the side to move makes the budget smaller;
//! - a budget of zero ends the search at once, still with a legal `bestmove`;
//! - with a clock in use the engine gets no time limit of its own: the depth and the nodes of the
//!   `go`, and no time;
//! - a `go` with only the other side's clock is a plain `go`: no limits, and only `stop` ends it;
//! - `movetime` wins over the clock: the engine gets the movetime, and the clock ends nothing;
//! - the clock of one search never ends a later search;
//! - after a search that the clock ended, the next search runs again;
//! - a clock that still has time to wait does not hold the session open, after `quit` or after
//!   the input ends;
//! - `isready` during a clock search is answered at once and does not disturb it.
//!
//! **Timing.** These tests measure real time. A search may end up to `EARLY_SLACK` before its
//! budget and up to `LATE_TOLERANCE` after it, so that a loaded machine does not fail them. A
//! test that would wait forever fails after `TIMEOUT` instead.
//!
//! Run only these tests with `cargo test -p uci --test uci_clock_tests`.

use std::io::{self, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::{Engine, EngineOption, OptionValue, Score, SearchInfo, SearchLimits};

/// How long a test waits for an answer, or for `run` to return, before it fails.
const TIMEOUT: Duration = Duration::from_secs(5);

/// The budget of a clock of 3000 ms without increment (`go wtime 3000`): 3000 / 10 - 50.
const SHORT_BUDGET: Duration = Duration::from_millis(250);

/// The budget of a clock of 13000 ms without increment (`go wtime 13000`): 13000 / 10 - 50.
const LONG_BUDGET: Duration = Duration::from_millis(1250);

/// How much before its budget a search may end: the test's own clock starts a little before the
/// session's, so this only covers rounding.
const EARLY_SLACK: Duration = Duration::from_millis(30);

/// How much after its budget a search may end, on a loaded machine.
const LATE_TOLERANCE: Duration = Duration::from_secs(1);

/// A wait after which a search with `SHORT_BUDGET` would long be over.
const PAST_SHORT_BUDGET: Duration = Duration::from_millis(600);

/// The position after 1. e4, Black to move.
const AFTER_E4: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";

/// How the slow engine's one report starts: once this line is out, a search is running.
const SEARCHING: &str = "info depth";

/// The answer to `stop` when nothing is searching.
const NO_SEARCH: &str = "info string no search is running";

/// A test engine whose search does not end by itself: it goes on until its run flag is `false`,
/// or until the time limit it was given has passed, and then answers with the first `n` legal
/// moves. It records what it is asked.
struct SlowEngine {
    /// The run flag it hands out and watches.
    run_flag: Arc<AtomicBool>,
    /// The position of every search, as FEN.
    questions: Vec<String>,
    /// The limits of every search, as they were passed.
    limits: Vec<Option<SearchLimits>>,
    /// The run flag at the start of every search: `true` lets the search run.
    running_at_start: Vec<bool>,
}

impl SlowEngine {
    /// A new engine that was asked nothing yet, its run flag at `false`.
    fn new() -> SlowEngine {
        SlowEngine {
            run_flag: Arc::new(AtomicBool::new(false)),
            questions: Vec::new(),
            limits: Vec::new(),
            running_at_start: Vec::new(),
        }
    }
}

impl Engine for SlowEngine {
    /// `Slow`.
    fn name(&self) -> &str {
        "Slow"
    }

    /// A handle to its run flag.
    fn run_flag(&self) -> Arc<AtomicBool> {
        // another handle to the same bool, not a copy
        Arc::clone(&self.run_flag)
    }

    /// No settings.
    fn options(&self) -> Vec<EngineOption> {
        Vec::new()
    }

    /// Does nothing: it has no settings.
    fn set_option(&mut self, _name: &str, _value: OptionValue) {}

    /// Does nothing.
    fn new_game(&mut self) {}

    /// Does nothing: the UCI layer passes its limits to `get_moves_with_info`.
    fn set_limits(&mut self, _limits: SearchLimits) {}

    /// Records the position, the limits and the run flag, reports once (so that a test can tell
    /// the search has started), then waits until the run flag is `false` or the time limit has
    /// passed, and answers with the first `n` legal moves.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        self.questions.push(pos.to_fen());
        self.running_at_start
            .push(self.run_flag.load(Ordering::Relaxed));
        // the time limit, if the engine was given one
        let time = limits.as_ref().and_then(|limits| limits.time);
        self.limits.push(limits);
        let moves = first_moves(pos, n);
        report(&SearchInfo {
            depth: 1,
            score: Score::Centipawns(0),
            nodes: 0,
            pv: moves.clone(),
        });
        let started = Instant::now();
        // wait until stopped, or the time limit ran out (no time limit: only the flag ends it)
        while self.run_flag.load(Ordering::Relaxed)
            && time.is_none_or(|time| started.elapsed() < time)
        {
            thread::sleep(Duration::from_millis(1));
        }
        moves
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

/// The `bestmove` line that the slow engine's answer gives in the position `fen`.
fn bestmove_in(fen: &str) -> String {
    let pos = Position::from_fen(fen).expect("test FENs are valid");
    match first_moves(&pos, 1).first() {
        Some(mv) => format!("bestmove {mv}"),
        None => "bestmove 0000".to_string(),
    }
}

/// How many of `lines` are `bestmove` lines.
fn bestmoves(lines: &[String]) -> usize {
    lines
        .iter()
        .filter(|line| line.starts_with("bestmove"))
        .count()
}

/// The limits an engine is called with, with only the given fields set.
fn limits(depth: Option<u32>, nodes: Option<u64>, time_ms: Option<u64>) -> Option<SearchLimits> {
    Some(SearchLimits {
        depth,
        nodes,
        time: time_ms.map(Duration::from_millis),
    })
}

/// Fails unless a search that took `elapsed` ended about at `budget`: not more than `EARLY_SLACK`
/// before it, not more than `LATE_TOLERANCE` after it.
fn assert_ended_at(elapsed: Duration, budget: Duration, input: &str) {
    assert!(
        elapsed + EARLY_SLACK >= budget,
        "{input:?} ended after {elapsed:?}, before its budget of {budget:?}"
    );
    assert!(
        elapsed <= budget + LATE_TOLERANCE,
        "{input:?} ended after {elapsed:?}, long after its budget of {budget:?}"
    );
}

/// Fails when a search started with the run flag at `false`: it would have ended at once,
/// stopped by nobody.
fn assert_every_search_started_running(engine: &SlowEngine) {
    assert!(
        engine.running_at_start.iter().all(|&running| running),
        "a search started with the run flag at false: {:?}",
        engine.running_at_start
    );
}

/// The input of a live session: the lines a test sends, read by `uci::run` as if from a pipe. A
/// read waits for the next line, and the input ends when the test drops its sender.
struct ChannelInput {
    /// The lines the test sends.
    lines: Receiver<String>,
    /// The bytes of the line being read, and how many of them were read already.
    pending: Vec<u8>,
    read: usize,
}

impl Read for ChannelInput {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // the last line is used up: wait for the next one
        if self.read == self.pending.len() {
            let Ok(line) = self.lines.recv() else {
                // the test closed the input
                return Ok(0);
            };
            self.pending = format!("{line}\n").into_bytes();
            self.read = 0;
        }
        // copy as much of the line as fits in the reader's buffer
        let count = buffer.len().min(self.pending.len() - self.read);
        buffer[..count].copy_from_slice(&self.pending[self.read..self.read + count]);
        self.read += count;
        Ok(count)
    }
}

/// The output of a live session: every finished line goes to the test at once.
struct ChannelOutput {
    /// Where the lines go.
    lines: Sender<String>,
    /// The line being written, until its line end comes.
    partial: Vec<u8>,
}

impl Write for ChannelOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // collect bytes until a line end, then send the whole line
        for &byte in bytes {
            if byte == b'\n' {
                let line = String::from_utf8_lossy(&self.partial).into_owned();
                self.partial.clear();
                // the test may have stopped listening: that is not the writer's error
                let _ = self.lines.send(line);
            } else {
                self.partial.push(byte);
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `uci::run` with a slow engine, running on its own thread, so that the test can send a command
/// and read the answers while a search runs.
struct Live {
    /// Where the test writes its commands; `None` once the input is closed.
    input: Option<Sender<String>>,
    /// The output lines as they arrive.
    output: Receiver<String>,
    /// Every output line read so far.
    seen: Vec<String>,
    /// What `run` returned and the engine, once `run` has returned.
    done: Receiver<(io::Result<()>, SlowEngine)>,
    /// The engine's run flag, to end a search that a failed test left running.
    run_flag: Arc<AtomicBool>,
}

impl Live {
    /// Starts `uci::run` with a new slow engine.
    fn start() -> Live {
        let mut engine = SlowEngine::new();
        let run_flag = engine.run_flag();
        // test → run, run → test, and run's result back at the end
        let (input, input_lines) = mpsc::channel();
        let (output_lines, output) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        // run the session on its own thread, so the test can talk to it meanwhile
        thread::spawn(move || {
            let result = {
                let input = BufReader::new(ChannelInput {
                    lines: input_lines,
                    pending: Vec::new(),
                    read: 0,
                });
                let mut output = ChannelOutput {
                    lines: output_lines,
                    partial: Vec::new(),
                };
                uci::run(input, &mut output, &mut engine)
            };
            // hand the result and the engine back to the test
            let _ = finished.send((result, engine));
        });
        Live {
            input: Some(input),
            output,
            seen: Vec::new(),
            done,
            run_flag,
        }
    }

    /// Sends one command line.
    fn send(&mut self, command: &str) {
        self.input
            .as_ref()
            .expect("the input is still open")
            .send(command.to_string())
            .expect("run reads its input");
    }

    /// Reads output lines until one starts with `prefix`, and returns them. Fails after
    /// `TIMEOUT`, or when `run` returns first.
    fn read_until(&mut self, prefix: &str) -> Vec<String> {
        let deadline = Instant::now() + TIMEOUT;
        let mut lines = Vec::new();
        loop {
            // wait for the next line, but only until the deadline
            match self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    let found = line.starts_with(prefix);
                    self.seen.push(line.clone());
                    lines.push(line);
                    if found {
                        return lines;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    panic!("no line starting with {prefix:?} within {TIMEOUT:?}, got {lines:?}")
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("run returned before a line starting with {prefix:?}, got {lines:?}")
                }
            }
        }
    }

    /// Sends `go` with these arguments and waits until the search has started.
    fn go(&mut self, arguments: &str) {
        self.send(&format!("go {arguments}"));
        self.read_until(SEARCHING);
    }

    /// Sends `go` with these arguments, sends nothing more, and waits for the `bestmove`, which
    /// must be `expected`. Returns the time from just before the `go` was sent until the
    /// `bestmove` arrived. Fails after `TIMEOUT` when the search does not end by itself.
    fn go_until_it_ends(&mut self, arguments: &str, expected: &str) -> Duration {
        let started = Instant::now();
        self.send(&format!("go {arguments}"));
        let answer = self.read_until("bestmove");
        let elapsed = started.elapsed();
        assert_eq!(
            answer.last().map(String::as_str),
            Some(expected),
            "go {arguments}"
        );
        assert_eq!(bestmoves(&answer), 1, "go {arguments}: {answer:?}");
        elapsed
    }

    /// Sends `isready` and returns the lines up to its `readyok`: an answer given at once to a
    /// command sent before it is among them.
    fn sync(&mut self) -> Vec<String> {
        self.send("isready");
        self.read_until("readyok")
    }

    /// Waits for `wait`, then fails unless the search is still running: no `bestmove` was
    /// written meanwhile. `input` names the `go` in the failure message.
    fn assert_still_searching_after(&mut self, wait: Duration, input: &str) {
        thread::sleep(wait);
        let lines = self.sync();
        assert_eq!(
            bestmoves(&lines),
            0,
            "{input:?} ended by itself within {wait:?}: {lines:?}"
        );
    }

    /// Sends `stop` and waits for the `bestmove`, which must be `expected`.
    fn stop(&mut self, expected: &str) {
        self.send("stop");
        let answer = self.read_until("bestmove");
        assert_eq!(answer.last().map(String::as_str), Some(expected));
    }

    /// Closes the input, as a GUI that goes away does.
    fn close_input(&mut self) {
        // dropping the sender ends the input
        self.input = None;
    }

    /// Waits for `run` to return, which must be without an error, and returns every output line
    /// of the session and the engine. The input stays as it is: still open unless the test
    /// closed it. Fails after `TIMEOUT`.
    fn end(mut self) -> (Vec<String>, SlowEngine) {
        let (result, engine) = self
            .done
            .recv_timeout(TIMEOUT)
            .unwrap_or_else(|_| panic!("run did not return within {TIMEOUT:?}"));
        result.expect("reading and writing channels does not fail");
        // the lines nobody read yet, without waiting
        let rest: Vec<String> = self.output.try_iter().collect();
        self.seen.extend(rest);
        // take the lines out; Drop still runs on self afterwards
        (std::mem::take(&mut self.seen), engine)
    }

    /// Closes the input and waits for `run` to return: see `end`.
    fn finish(mut self) -> (Vec<String>, SlowEngine) {
        self.close_input();
        self.end()
    }
}

/// Ends the session of a test that failed: stops the search and closes the input, so that the
/// thread running `run` does not stay behind.
impl Drop for Live {
    fn drop(&mut self) {
        self.run_flag.store(false, Ordering::Relaxed);
        self.input = None;
    }
}

// 1. a `go` with the clock of the side to move ends by itself, about at its budget, with one
//    `bestmove` that is a legal move; nothing is searching afterwards
#[test]
fn a_clock_search_ends_by_itself_at_its_budget() {
    let mut live = Live::start();
    let elapsed = live.go_until_it_ends("wtime 3000", &bestmove_in(START_FEN));
    assert_ended_at(elapsed, SHORT_BUDGET, "go wtime 3000");
    live.send("stop");
    let answer = live.read_until("info string");
    assert_eq!(answer, [NO_SEARCH]);
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN]);
    assert_every_search_started_running(&engine);
}

// 2. a clock search reports before it ends: its `info` line is out while the budget still runs
#[test]
fn a_clock_search_is_running_before_its_budget_is_over() {
    let mut live = Live::start();
    let started = Instant::now();
    live.send("go wtime 13000");
    let start = live.read_until(SEARCHING);
    assert_eq!(bestmoves(&start), 0, "{start:?}");
    let answer = live.read_until("bestmove");
    assert_ended_at(started.elapsed(), LONG_BUDGET, "go wtime 13000");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_every_search_started_running(&engine);
}

// 3. White to move: White's clock gives the budget, whatever Black's clock and increment are
//    (much longer, much shorter, or with an increment larger than the budget)
#[test]
fn white_to_move_uses_the_white_clock() {
    for arguments in [
        "wtime 3000 btime 600000",
        "btime 600000 wtime 3000",
        "wtime 3000 btime 400",
        "wtime 3000 btime 3000 binc 2000",
    ] {
        let mut live = Live::start();
        let elapsed = live.go_until_it_ends(arguments, &bestmove_in(START_FEN));
        assert_ended_at(elapsed, SHORT_BUDGET, arguments);
        let (lines, engine) = live.finish();
        assert_eq!(bestmoves(&lines), 1, "go {arguments}: {lines:?}");
        assert_every_search_started_running(&engine);
    }
}

// 4. Black to move: Black's clock gives the budget, whatever White's clock and increment are
#[test]
fn black_to_move_uses_the_black_clock() {
    for arguments in [
        "btime 3000 wtime 600000",
        "wtime 600000 btime 3000",
        "btime 3000 wtime 400",
        "btime 3000 wtime 3000 winc 2000",
    ] {
        let mut live = Live::start();
        live.send(&format!("position fen {AFTER_E4}"));
        let elapsed = live.go_until_it_ends(arguments, &bestmove_in(AFTER_E4));
        assert_ended_at(elapsed, SHORT_BUDGET, arguments);
        let (lines, engine) = live.finish();
        assert_eq!(bestmoves(&lines), 1, "go {arguments}: {lines:?}");
        assert_eq!(engine.questions, [AFTER_E4], "go {arguments}");
        assert_every_search_started_running(&engine);
    }
}

// 5. Black to move after `position startpos moves e2e4`: the side to move comes from the
//    session's position, with its moves played
#[test]
fn the_side_to_move_is_taken_after_the_moves_of_the_position() {
    let mut live = Live::start();
    live.send("position startpos moves e2e4");
    let arguments = "wtime 600000 btime 3000";
    let started = Instant::now();
    live.send(&format!("go {arguments}"));
    let answer = live.read_until("bestmove");
    assert_ended_at(started.elapsed(), SHORT_BUDGET, arguments);
    assert_eq!(bestmoves(&answer), 1, "{answer:?}");
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_eq!(engine.questions.len(), 1);
    assert_every_search_started_running(&engine);
}

// 6. the increment of the side to move makes the budget smaller: a clock of 23000 ms with an
//    increment of 2000 ms ends after about 250 ms, not about 2250 ms
#[test]
fn the_increment_of_the_side_to_move_is_subtracted() {
    let cases = [
        (START_FEN, "wtime 23000 winc 2000"),
        (START_FEN, "wtime 23000 winc 2000 btime 23000 binc 0"),
        (AFTER_E4, "btime 23000 binc 2000"),
        (AFTER_E4, "btime 23000 binc 2000 wtime 23000 winc 0"),
    ];
    for (fen, arguments) in cases {
        let mut live = Live::start();
        live.send(&format!("position fen {fen}"));
        let elapsed = live.go_until_it_ends(arguments, &bestmove_in(fen));
        assert_ended_at(elapsed, SHORT_BUDGET, arguments);
        let (lines, engine) = live.finish();
        assert_eq!(bestmoves(&lines), 1, "go {arguments}: {lines:?}");
        assert_every_search_started_running(&engine);
    }
}

// 7. a budget of zero ends the search at once, still with one legal `bestmove`: a clock too
//    short for the margin, an increment that eats the whole budget, and an empty clock
#[test]
fn a_budget_of_zero_ends_the_search_at_once() {
    for arguments in ["wtime 400", "wtime 5000 winc 1000", "wtime 0"] {
        let mut live = Live::start();
        let elapsed = live.go_until_it_ends(arguments, &bestmove_in(START_FEN));
        assert_ended_at(elapsed, Duration::ZERO, arguments);
        let (lines, engine) = live.finish();
        assert_eq!(bestmoves(&lines), 1, "go {arguments}: {lines:?}");
        assert_eq!(engine.questions, [START_FEN], "go {arguments}");
    }
}

// 8. after a search with a budget of zero, the next search runs again for its own budget
#[test]
fn a_search_after_a_budget_of_zero_runs_for_its_own_budget() {
    let mut live = Live::start();
    live.go_until_it_ends("wtime 400", &bestmove_in(START_FEN));
    let elapsed = live.go_until_it_ends("wtime 3000", &bestmove_in(START_FEN));
    assert_ended_at(elapsed, SHORT_BUDGET, "go wtime 3000, after go wtime 400");
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.running_at_start.get(1), Some(&true));
}

// 9. with a clock in use the engine is given no time limit of its own: it is called with the
//    depth and the nodes of the `go`, and no time
#[test]
fn a_clock_search_gives_the_engine_the_depth_and_nodes_but_no_time() {
    let cases = [
        ("wtime 3000", limits(None, None, None)),
        ("depth 5 wtime 3000", limits(Some(5), None, None)),
        ("wtime 3000 depth 5", limits(Some(5), None, None)),
        ("nodes 1000 wtime 3000", limits(None, Some(1000), None)),
        (
            "wtime 3000 btime 3000 winc 0 binc 0 depth 5 nodes 1000",
            limits(Some(5), Some(1000), None),
        ),
    ];
    for (arguments, expected) in cases {
        let mut live = Live::start();
        let elapsed = live.go_until_it_ends(arguments, &bestmove_in(START_FEN));
        assert_ended_at(elapsed, SHORT_BUDGET, arguments);
        let (_, engine) = live.finish();
        assert_eq!(engine.limits, vec![expected], "go {arguments}");
        assert_every_search_started_running(&engine);
    }
}

// 10. a `go` with only the other side's clock is a plain `go`: the engine gets no limits, the
//     search is still running long after that clock's budget, and `stop` ends it
#[test]
fn only_the_other_sides_clock_is_no_clock_limit() {
    let cases = [
        (START_FEN, "btime 3000"),
        (START_FEN, "btime 300"),
        (AFTER_E4, "wtime 3000"),
        (AFTER_E4, "wtime 300"),
    ];
    for (fen, arguments) in cases {
        let mut live = Live::start();
        live.send(&format!("position fen {fen}"));
        live.go(arguments);
        live.assert_still_searching_after(PAST_SHORT_BUDGET, arguments);
        live.stop(&bestmove_in(fen));
        let (lines, engine) = live.finish();
        assert_eq!(bestmoves(&lines), 1, "go {arguments}: {lines:?}");
        assert_eq!(engine.limits, vec![None::<SearchLimits>], "go {arguments}");
        assert_every_search_started_running(&engine);
    }
}

// 11. `movetime` wins over the clock, movetime longer than the budget: the engine gets the
//     movetime, the search is still running after the budget has passed, and `stop` ends it
#[test]
fn a_movetime_longer_than_the_budget_is_not_cut_by_the_clock() {
    for arguments in ["movetime 4000 wtime 3000", "wtime 3000 movetime 4000"] {
        let mut live = Live::start();
        live.go(arguments);
        live.assert_still_searching_after(PAST_SHORT_BUDGET, arguments);
        live.stop(&bestmove_in(START_FEN));
        let (lines, engine) = live.finish();
        assert_eq!(bestmoves(&lines), 1, "go {arguments}: {lines:?}");
        assert_eq!(
            engine.limits,
            vec![limits(None, None, Some(4000))],
            "go {arguments}"
        );
        assert_every_search_started_running(&engine);
    }
}

// 12. `movetime` wins over the clock, movetime shorter than the budget: the engine gets the
//     movetime and the search ends at the movetime, long before the budget
#[test]
fn a_movetime_shorter_than_the_budget_ends_the_search_at_the_movetime() {
    let movetime = Duration::from_millis(200);
    for arguments in ["movetime 200 wtime 600000", "wtime 600000 movetime 200"] {
        let mut live = Live::start();
        let elapsed = live.go_until_it_ends(arguments, &bestmove_in(START_FEN));
        assert_ended_at(elapsed, movetime, arguments);
        let (lines, engine) = live.finish();
        assert_eq!(bestmoves(&lines), 1, "go {arguments}: {lines:?}");
        assert_eq!(
            engine.limits,
            vec![limits(None, None, Some(200))],
            "go {arguments}"
        );
        assert_every_search_started_running(&engine);
    }
}

// 13. `movetime` with a depth and a clock: the engine gets the limits as the `go` gave them
#[test]
fn a_movetime_with_a_clock_passes_the_limits_as_given() {
    let mut live = Live::start();
    let arguments = "depth 5 movetime 200 wtime 600000 winc 1000";
    let elapsed = live.go_until_it_ends(arguments, &bestmove_in(START_FEN));
    assert_ended_at(elapsed, Duration::from_millis(200), arguments);
    let (_, engine) = live.finish();
    assert_eq!(engine.limits, vec![limits(Some(5), None, Some(200))]);
    assert_every_search_started_running(&engine);
}

// 14. a clock search stopped early by `stop`, then a plain `go` at once: the second search is
//     still running long after the first budget would have ended, and `stop` ends it
#[test]
fn the_clock_of_a_stopped_search_does_not_end_a_plain_search_after_it() {
    let mut live = Live::start();
    live.go("wtime 3000");
    live.stop(&bestmove_in(START_FEN));
    live.go("");
    live.assert_still_searching_after(PAST_SHORT_BUDGET, "go, after a stopped go wtime 3000");
    live.stop(&bestmove_in(START_FEN));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(
        engine.limits,
        vec![limits(None, None, None), None::<SearchLimits>]
    );
    assert_every_search_started_running(&engine);
}

// 15. a clock search stopped early by `stop`, then a clock search with a longer budget at once:
//     the second search ends about at its own budget, not at the first one's
#[test]
fn the_clock_of_a_stopped_search_does_not_end_a_longer_clock_search_after_it() {
    let mut live = Live::start();
    live.go("wtime 3000");
    live.stop(&bestmove_in(START_FEN));
    let elapsed = live.go_until_it_ends("wtime 13000", &bestmove_in(START_FEN));
    assert_ended_at(
        elapsed,
        LONG_BUDGET,
        "go wtime 13000, after a stopped go wtime 3000",
    );
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_every_search_started_running(&engine);
}

// 16. a clock search stopped early by `stop`, then a `movetime` search longer than the first
//     budget: the second search ends at its movetime
#[test]
fn the_clock_of_a_stopped_search_does_not_end_a_movetime_search_after_it() {
    let mut live = Live::start();
    live.go("wtime 3000");
    live.stop(&bestmove_in(START_FEN));
    let elapsed = live.go_until_it_ends("movetime 1250", &bestmove_in(START_FEN));
    assert_ended_at(
        elapsed,
        Duration::from_millis(1250),
        "go movetime 1250, after a stopped go wtime 3000",
    );
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_every_search_started_running(&engine);
}

// 17. `stop` ends a clock search before its budget, with one `bestmove`; no second `bestmove`
//     comes when the budget is over
#[test]
fn stop_ends_a_clock_search_before_its_budget() {
    let mut live = Live::start();
    let started = Instant::now();
    live.go("wtime 13000");
    live.stop(&bestmove_in(START_FEN));
    // the budget of the stopped search passes
    thread::sleep((LONG_BUDGET + PAST_SHORT_BUDGET).saturating_sub(started.elapsed()));
    let after = live.sync();
    assert_eq!(after, ["readyok"]);
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_every_search_started_running(&engine);
}

// 18. after a search that the clock ended, the next search runs again: two clock searches in a
//     row each take about the budget and each answer one `bestmove`
#[test]
fn a_new_search_runs_after_the_clock_ended_one() {
    let mut live = Live::start();
    for round in 1..=2 {
        let elapsed = live.go_until_it_ends("wtime 3000", &bestmove_in(START_FEN));
        assert_ended_at(
            elapsed,
            SHORT_BUDGET,
            &format!("go wtime 3000, round {round}"),
        );
    }
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, START_FEN]);
    assert_eq!(engine.running_at_start, [true, true]);
}

// 19. after a search that the clock ended, a plain `go` runs until `stop`
#[test]
fn a_plain_search_runs_after_the_clock_ended_one() {
    let mut live = Live::start();
    live.go_until_it_ends("wtime 3000", &bestmove_in(START_FEN));
    live.go("");
    live.assert_still_searching_after(PAST_SHORT_BUDGET, "go, after go wtime 3000 ended");
    live.stop(&bestmove_in(START_FEN));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.running_at_start, [true, true]);
}

// 20. `quit` during a clock search with a long budget: the search answers `bestmove` and `run`
//     returns, without waiting for the budget
#[test]
fn quit_during_a_clock_search_does_not_wait_for_the_budget() {
    let mut live = Live::start();
    live.go("wtime 600000");
    live.send("quit");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let (lines, engine) = live.end();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_every_search_started_running(&engine);
}

// 21. a clock search with a long budget ended early by `stop`, then the input ends: `run`
//     returns, without waiting for the budget
#[test]
fn a_stopped_clock_search_does_not_hold_the_session_open_when_the_input_ends() {
    let mut live = Live::start();
    live.go("wtime 600000");
    live.stop(&bestmove_in(START_FEN));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_every_search_started_running(&engine);
}

// 22. a clock search with a long budget ended early by `stop`, then `quit`: `run` returns while
//     the input is still open
#[test]
fn a_stopped_clock_search_does_not_hold_the_session_open_after_quit() {
    let mut live = Live::start();
    live.go("wtime 600000");
    live.stop(&bestmove_in(START_FEN));
    live.send("quit");
    let (lines, engine) = live.end();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_every_search_started_running(&engine);
}

// 23. `isready` during a clock search is answered `readyok` at once, before the `bestmove`, and
//     the search still ends about at its budget
#[test]
fn isready_is_answered_during_a_clock_search() {
    let mut live = Live::start();
    let started = Instant::now();
    live.go("wtime 13000");
    let ready = live.sync();
    assert_eq!(ready, ["readyok"]);
    assert!(
        started.elapsed() < LONG_BUDGET,
        "readyok came after {:?}, not during the search",
        started.elapsed()
    );
    let answer = live.read_until("bestmove");
    assert_ended_at(
        started.elapsed(),
        LONG_BUDGET,
        "go wtime 13000, with isready",
    );
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_every_search_started_running(&engine);
}
