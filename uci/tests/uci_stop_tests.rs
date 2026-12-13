//! # Stopping a search (CE-10, subtask CE-92)
//!
//! **What is tested.** `uci::run` with a slow engine, one that searches until its run flag goes
//! to `false` (or until the time limit it was given), talked to while it searches: mostly one
//! command at a time (send a line, wait for an answer, send the next), sometimes a few lines back
//! to back, as a fast GUI sends them.
//! - a search runs while the loop keeps reading: its `info` line comes out before anything
//!   stops it, and `isready` is answered `readyok` during it at once, without stopping it, also
//!   while commands wait;
//! - `stop` ends the search, which answers `bestmove` with a legal move, once; the next `go`
//!   searches again (the run flag is set back); a second `stop` gives no second `bestmove`;
//! - with `stop_search_flag` off (the default), `position`, `go`, `ucinewgame` and `setoption` that
//!   arrive during a search get no answer and do not stop it: they wait in a queue and run in
//!   order right after the search's `bestmove` (after `stop`, or after the search's own limit);
//! - with `stop_search_flag` on, such a command first stops the search, which answers `bestmove`,
//!   and then the command runs;
//! - while a search is stopping, more such commands join the queue, whatever `stop_search_flag` is;
//! - a queued command runs as if it had just arrived: a queued `go` starts a new search, and the
//!   queued commands after it wait for that search too;
//! - `quit` during a search stops it, the search answers `bestmove`, and `run` returns, whatever
//!   `stop_search_flag` is, and without waiting for the input to end; commands still waiting are
//!   thrown away;
//! - when the input ends during a search, the search runs to its own limit and answers
//!   `bestmove`, the queue still runs (a queued `go` still searches), and then `run` returns;
//! - once a search has ended by itself, nothing is blocked any more, and `stop` answers that no
//!   search is running.
//!
//! Every search must start with the run flag at `true` (the slow engine's own flag starts at
//! `false`), or it would end at once and look stopped: every test checks that at its end.
//!
//! A test that would wait forever (a `stop` that stops nothing) fails after `TIMEOUT` instead.
//!
//! Run only these tests with `cargo test -p uci --test uci_stop_tests`.

use std::io::{self, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::{Engine, EngineOption, OptionKind, OptionValue, Score, SearchInfo, SearchLimits};

/// How long a test waits for an answer, or for `run` to return, before it fails.
const TIMEOUT: Duration = Duration::from_secs(5);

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
    /// The run flag at the start of every search: `true` lets the search run.
    running_at_start: Vec<bool>,
    /// Every `set_option` call.
    settings: Vec<(String, OptionValue)>,
    /// How many times `new_game` was called.
    new_games: usize,
}

impl SlowEngine {
    /// A new engine that was asked nothing yet, its run flag at `false`.
    fn new() -> SlowEngine {
        SlowEngine {
            run_flag: Arc::new(AtomicBool::new(false)),
            questions: Vec::new(),
            running_at_start: Vec::new(),
            settings: Vec::new(),
            new_games: 0,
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

    /// One number setting.
    fn options(&self) -> Vec<EngineOption> {
        vec![EngineOption {
            name: "Hash".to_string(),
            kind: OptionKind::Spin {
                default: 16,
                min: 1,
                max: 1024,
            },
        }]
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

    /// Records the position, reports once (so that a test can tell the search has started), then
    /// waits until the run flag is `false` or the time limit has passed, and answers with the
    /// first `n` legal moves.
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
        let moves = first_moves(pos, n);
        report(&SearchInfo {
            depth: 1,
            score: Score::Centipawns(0),
            nodes: 0,
            pv: moves.clone(),
        });
        // the movetime, if the go gave one
        let time = limits.and_then(|limits| limits.time);
        let started = Instant::now();
        // wait until stopped, or the movetime ran out (no movetime: only a stop ends it)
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
    /// Starts `uci::run` with a new slow engine, and sets `stop_search_flag` first when it is to be
    /// on.
    fn start(stop_search_flag: bool) -> Live {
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
        let mut live = Live {
            input: Some(input),
            output,
            seen: Vec::new(),
            done,
            run_flag,
        };
        if stop_search_flag {
            live.send("setoption name stop_search_flag value true");
        }
        live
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

    /// Sends `isready` and returns the lines up to its `readyok`: an answer given at once to a
    /// command sent before it is among them.
    fn sync(&mut self) -> Vec<String> {
        self.send("isready");
        self.read_until("readyok")
    }

    /// Closes the input, as a GUI that goes away does.
    fn close_input(&mut self) {
        // dropping the sender ends the input
        self.input = None;
    }

    /// Waits for `run` to return, which must be without an error, and returns every output line
    /// of the session and the engine. The input stays as it is: still open unless the test
    /// closed it. Fails after `TIMEOUT`, and when a search started with the run flag at `false`
    /// (it would have ended at once, stopped by nobody).
    fn end(mut self) -> (Vec<String>, SlowEngine) {
        let (result, engine) = self
            .done
            .recv_timeout(TIMEOUT)
            .unwrap_or_else(|_| panic!("run did not return within {TIMEOUT:?}"));
        result.expect("reading and writing channels does not fail");
        assert!(
            engine.running_at_start.iter().all(|&running| running),
            "a search started with the run flag at false: {:?}",
            engine.running_at_start
        );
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

// 1. a search runs while the loop keeps reading: its `info` line comes out before anything stops
//    it, then `stop` ends it and it answers `bestmove` with its move, once
#[test]
fn stop_ends_a_running_search() {
    let mut live = Live::start(false);
    live.send("go");
    let started = live.read_until(SEARCHING);
    assert_eq!(bestmoves(&started), 0, "{started:?}");
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN]);
}

// 2. `isready` during a search is answered `readyok` at once and does not stop the search,
//    whatever `stop_search_flag` is: the `bestmove` comes only after `stop`
#[test]
fn isready_is_answered_during_a_search() {
    for stop_search_flag in [false, true] {
        let mut live = Live::start(stop_search_flag);
        live.go("");
        live.send("isready");
        let ready = live.read_until("readyok");
        assert_eq!(
            bestmoves(&ready),
            0,
            "stop_search_flag {stop_search_flag}: {ready:?}"
        );
        live.send("stop");
        live.read_until("bestmove");
        let (lines, _) = live.finish();
        assert_eq!(
            bestmoves(&lines),
            1,
            "stop_search_flag {stop_search_flag}: {lines:?}"
        );
    }
}

// 3. after a stopped search, the next `go` searches again until it is stopped: the run flag was
//    set back before the second search
#[test]
fn a_new_search_runs_after_a_stopped_one() {
    let mut live = Live::start(false);
    for _ in 0..2 {
        live.go("");
        live.send("stop");
        let answer = live.read_until("bestmove");
        assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    }
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions.len(), 2);
}

// 4. `stop` twice gives one `bestmove`: the second one finds nothing to stop
#[test]
fn a_second_stop_gives_no_second_bestmove() {
    let mut live = Live::start(false);
    live.go("");
    live.send("stop");
    live.send("stop");
    live.send("isready");
    live.read_until("readyok");
    let (lines, _) = live.finish();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
}

// 5. with `stop_search_flag` off (the default), commands that arrive during a search get no answer
//    and the search goes on; after its `bestmove` they run in order: the queued `go` searches the
//    queued position, and the `ucinewgame` and `setoption` after it wait for that second search
//    and reach the engine once it ends
#[test]
fn stop_search_flag_off_queues_commands_until_the_search_ends() {
    let mut live = Live::start(false);
    live.go("");
    for queued in [
        "position startpos moves e2e4",
        "go",
        "ucinewgame",
        "setoption name Hash value 64",
    ] {
        live.send(queued);
    }
    // no answer to any of them, and the search still runs
    let waiting = live.sync();
    assert_eq!(waiting, ["readyok"]);
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    // the queued `go` starts a second search, and the commands after it do not stop it
    live.read_until(SEARCHING);
    let waiting = live.sync();
    assert_eq!(waiting, ["readyok"]);
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    // the second `stop` found the second search still running
    assert!(!lines.iter().any(|line| line == NO_SEARCH), "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, AFTER_E4]);
    assert_eq!(engine.new_games, 1);
    assert_eq!(
        engine.settings,
        [("Hash".to_string(), OptionValue::Spin(64))]
    );
}

// 6. with `stop_search_flag` on, `position` during a search stops it: the search answers `bestmove`
//    for the old position, and the next `go` searches the new one
#[test]
fn stop_search_flag_on_position_stops_the_search_and_then_runs() {
    let mut live = Live::start(true);
    live.go("");
    live.send("position startpos moves e2e4");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    live.go("");
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, AFTER_E4]);
}

// 7. with `stop_search_flag` on, a second `go` stops the first search, which answers `bestmove`,
//    and then starts its own
#[test]
fn stop_search_flag_on_go_stops_the_search_and_starts_a_new_one() {
    let mut live = Live::start(true);
    live.go("");
    live.send("go");
    live.read_until("bestmove");
    live.read_until(SEARCHING);
    live.send("stop");
    live.read_until("bestmove");
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions.len(), 2);
}

// 8. with `stop_search_flag` on, `ucinewgame` and `setoption` during a search stop it, the search
//    answers `bestmove`, and then they reach the engine
#[test]
fn stop_search_flag_on_ucinewgame_and_setoption_reach_the_engine() {
    let mut live = Live::start(true);
    for command in ["ucinewgame", "setoption name Hash value 64"] {
        live.go("");
        live.send(command);
        live.read_until("bestmove");
    }
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.new_games, 1);
    assert_eq!(
        engine.settings,
        [("Hash".to_string(), OptionValue::Spin(64))]
    );
}

// 9. `quit` during a search stops it, whatever `stop_search_flag` is: the search answers `bestmove`
//    and `run` returns, without waiting for the input to end
#[test]
fn quit_stops_the_search_and_ends_the_session() {
    for stop_search_flag in [false, true] {
        let mut live = Live::start(stop_search_flag);
        live.go("");
        live.send("quit");
        let answer = live.read_until("bestmove");
        assert_eq!(
            answer.last(),
            Some(&bestmove_in(START_FEN)),
            "stop_search_flag {stop_search_flag}"
        );
        let (lines, _) = live.end();
        assert_eq!(
            bestmoves(&lines),
            1,
            "stop_search_flag {stop_search_flag}: {lines:?}"
        );
    }
}

// 10. `quit` when nothing is searching ends the session while the input is still open: nothing
//     keeps waiting for a next line
#[test]
fn quit_ends_the_session_while_the_input_is_open() {
    let mut live = Live::start(false);
    live.send("isready");
    live.read_until("readyok");
    live.send("quit");
    let (lines, engine) = live.end();
    assert_eq!(lines, ["readyok"]);
    assert!(engine.questions.is_empty());
}

// 11. when the input ends during a search, the search is not stopped: it runs to its own limit
//     and answers `bestmove` before `run` returns
#[test]
fn a_search_is_waited_for_when_the_input_ends() {
    let mut live = Live::start(false);
    let started = Instant::now();
    live.go("movetime 300");
    live.close_input();
    let answer = live.read_until("bestmove");
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "the search was stopped after {:?}",
        started.elapsed()
    );
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let (lines, _) = live.end();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
}

// 12. once a search has ended by itself, nothing is searching: `stop` says so, and `position` is
//     not blocked (the next search is from the new position)
#[test]
fn nothing_is_blocked_after_a_search_ended_by_itself() {
    let mut live = Live::start(false);
    live.go("movetime 50");
    live.read_until("bestmove");
    live.send("stop");
    let answer = live.read_until("info string");
    assert_eq!(answer, [NO_SEARCH]);
    live.send("position startpos moves e2e4");
    live.go("movetime 50");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, _) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
}

// 13. with `stop_search_flag` off, `stop`, `position` and `go` sent back to back: the stopping
//     search answers one `bestmove` for the old position, then the `go` searches the new one
#[test]
fn position_and_go_right_after_stop_wait_for_the_bestmove() {
    let mut live = Live::start(false);
    live.go("");
    live.send("stop");
    live.send("position startpos moves e2e4");
    live.send("go");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let started = live.read_until(SEARCHING);
    assert_eq!(bestmoves(&started), 0, "{started:?}");
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, AFTER_E4]);
}

// 14. with `stop_search_flag` on, `position` and `go` sent back to back during a search: the
//     `position` stops it, the `go` waits too, so one `bestmove` for the old position, then a
//     search of the new one
#[test]
fn stop_search_flag_on_position_and_go_back_to_back_search_the_new_position() {
    let mut live = Live::start(true);
    live.go("");
    live.send("position startpos moves e2e4");
    live.send("go");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let started = live.read_until(SEARCHING);
    assert_eq!(bestmoves(&started), 0, "{started:?}");
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, AFTER_E4]);
}

// 15. `stop`, `position` and `quit` sent back to back, whatever `stop_search_flag` is: one
//     `bestmove`, the waiting `position` is thrown away, and `run` returns while the input is open
#[test]
fn quit_while_stopping_throws_away_the_waiting_commands() {
    for stop_search_flag in [false, true] {
        let mut live = Live::start(stop_search_flag);
        live.go("");
        live.send("stop");
        live.send("position startpos moves e2e4");
        live.send("quit");
        let answer = live.read_until("bestmove");
        assert_eq!(
            answer.last(),
            Some(&bestmove_in(START_FEN)),
            "stop_search_flag {stop_search_flag}"
        );
        let (lines, engine) = live.end();
        assert_eq!(
            bestmoves(&lines),
            1,
            "stop_search_flag {stop_search_flag}: {lines:?}"
        );
        assert_eq!(
            engine.questions,
            [START_FEN],
            "stop_search_flag {stop_search_flag}"
        );
    }
}

// 16. with `stop_search_flag` off, `quit` during a search with commands waiting: the search
//     answers `bestmove` and `run` returns; the waiting `position` and `go` never run
#[test]
fn quit_during_a_search_throws_away_the_queue() {
    let mut live = Live::start(false);
    live.go("");
    live.send("position startpos moves e2e4");
    live.send("go");
    let waiting = live.sync();
    assert_eq!(waiting, ["readyok"]);
    live.send("quit");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    let (lines, engine) = live.end();
    assert_eq!(bestmoves(&lines), 1, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN]);
}

// 17. with `stop_search_flag` off, `position` during a search that ends by its own limit gets no
//     answer; it runs after the search's `bestmove`, so the next `go` searches the new position
#[test]
fn a_queued_position_runs_after_a_search_ends_by_itself() {
    let mut live = Live::start(false);
    live.go("movetime 300");
    live.send("position startpos moves e2e4");
    let waiting = live.sync();
    assert_eq!(waiting, ["readyok"]);
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    live.go("");
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, AFTER_E4]);
}

// 18. the input ends while a search is stopping, with `position` and `go movetime` waiting: the
//     search answers `bestmove`, the queued `go` still searches the new position and answers
//     `bestmove` at its limit, and then `run` returns
#[test]
fn the_queue_still_runs_when_the_input_ends() {
    let mut live = Live::start(false);
    live.go("");
    live.send("stop");
    live.send("position startpos moves e2e4");
    live.send("go movetime 100");
    live.close_input();
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    live.read_until(SEARCHING);
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, engine) = live.end();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, AFTER_E4]);
}

// 19. with `stop_search_flag` off, `isready` while a `position` waits is answered at once, before
//     any `bestmove`, and the waiting `position` still runs after the search
#[test]
fn isready_is_answered_while_commands_wait() {
    let mut live = Live::start(false);
    live.go("");
    live.send("position startpos moves e2e4");
    let ready = live.sync();
    assert_eq!(ready, ["readyok"]);
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(START_FEN)));
    live.go("");
    live.send("stop");
    let answer = live.read_until("bestmove");
    assert_eq!(answer.last(), Some(&bestmove_in(AFTER_E4)));
    let (lines, engine) = live.finish();
    assert_eq!(bestmoves(&lines), 2, "{lines:?}");
    assert_eq!(engine.questions, [START_FEN, AFTER_E4]);
}
