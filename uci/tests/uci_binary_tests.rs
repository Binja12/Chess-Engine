//! # UCI binary (CE-10, subtasks CE-91 and CE-94)
//!
//! **What is tested.** The compiled `uci` binary, with the random engine behind it, talked to
//! through pipes one command at a time, the way a GUI does: it waits for each answer before it
//! sends the next command. An answer that is never flushed makes these tests fail after
//! `TIMEOUT` instead of hanging.
//! - a whole session: `uci` → `uciok`, `isready` → `readyok`, `position` and `go` → the random
//!   engine's `info` line and a legal `bestmove` (the move the `info` line shows), `quit` → the
//!   process ends successfully;
//! - the process also ends when its input is closed without `quit` (the GUI went away);
//! - the engine is the one named on the command line, in any case (`uci random`), and the random
//!   engine without a name; an unknown name or more than one argument ends the process at once
//!   with exit code 2 and a message on stderr, leaving stdout (the protocol's channel) empty.
//!
//! Run only these tests with `cargo test -p uci --test uci_binary_tests`.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use board::movegen::legal_moves;
use board::position::Position;

/// How long a test waits for an answer, or for the process to end, before it fails.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The position after 1. e4, Black to move.
const AFTER_E4: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";

/// The `uci` binary, running: its input, and its output lines as they arrive (a thread reads
/// them, so that waiting for one can time out).
struct EngineProcess {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl EngineProcess {
    /// Starts the binary with these command line arguments, and piped input and output.
    fn start(args: &[&str]) -> EngineProcess {
        let mut child = Command::new(env!("CARGO_BIN_EXE_uci"))
            .args(args)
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

    /// Closes the engine's input, as a GUI that goes away does.
    fn close_input(&mut self) {
        self.input = None;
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

// 1. a whole session, one command at a time, the way a GUI talks to the engine; without a name on
//    the command line, the engine is the random one
#[test]
fn a_gui_session_one_command_at_a_time() {
    let mut engine = EngineProcess::start(&[]);
    engine.send("uci");
    let hello = engine.read_until("uciok");
    assert!(
        hello.contains(&format!("id name {} (Random)", uci::NAME)),
        "{hello:?}"
    );
    assert!(hello.contains(&"id author Binja".to_string()), "{hello:?}");

    engine.send("isready");
    engine.read_until("readyok");

    engine.send("position startpos moves e2e4");
    engine.send("go movetime 100");
    let answer = engine.read_until("bestmove ");
    let played = answer
        .last()
        .and_then(|line| line.strip_prefix("bestmove "))
        .expect("the last line is the bestmove");
    let mut after_e4 = Position::from_fen(AFTER_E4).expect("the FEN is valid");
    let legal: Vec<String> = legal_moves(&mut after_e4)
        .as_slice()
        .iter()
        .map(|mv| mv.to_string())
        .collect();
    assert!(
        legal.iter().any(|mv| mv == played),
        "{played} is not a legal move after 1. e4"
    );
    // the random engine's one report: depth 1, no idea of the score, Black's 20 legal moves looked
    // at, and the move it plays
    let info = format!("info depth 1 score cp 0 nodes 20 pv {played}");
    assert!(answer.contains(&info), "{answer:?}");

    engine.send("quit");
    assert!(engine.wait().success());
}

// 2. the process ends when its input is closed without `quit`
#[test]
fn closing_the_input_ends_the_process() {
    let mut engine = EngineProcess::start(&[]);
    engine.send("isready");
    engine.read_until("readyok");
    engine.close_input();
    assert!(engine.wait().success());
}

// 3. the engine is the one named on the command line, in any case
#[test]
fn the_engine_is_named_on_the_command_line() {
    for name in ["random", "Random", "RANDOM"] {
        let mut engine = EngineProcess::start(&[name]);
        engine.send("uci");
        let hello = engine.read_until("uciok");
        assert!(
            hello.contains(&format!("id name {} (Random)", uci::NAME)),
            "{name}: {hello:?}"
        );
        engine.send("go");
        engine.read_until("bestmove ");
        engine.send("quit");
        assert!(engine.wait().success(), "{name}");
    }
}

// 4. an unknown engine, or more than one argument, ends the process at once with exit code 2 and
//    a message on stderr that names the engines there are; stdout, the protocol's channel, stays
//    empty
#[test]
fn a_wrong_command_line_fails_with_a_message() {
    let cases: [&[&str]; 2] = [&["nosuch"], &["random", "extra"]];
    for args in cases {
        let result = Command::new(env!("CARGO_BIN_EXE_uci"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("the uci binary starts");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(
            result.stdout.is_empty(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert!(
            stderr.contains("usage: uci") && stderr.contains("random"),
            "{args:?}: {stderr}"
        );
    }
}
