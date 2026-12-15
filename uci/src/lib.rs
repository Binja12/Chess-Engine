//! The UCI protocol (Universal Chess Interface): how chess GUIs such as Cute Chess, and
//! lichess-bot, talk to an engine, one text command per line in, one answer per line out.
//! [`run`] reads the commands and answers them with any [`Engine`]; the `uci` binary (main.rs)
//! runs it on stdin and stdout.
//!
//! The UCI layer holds the game: `position` sets up a position and plays its moves, so the engine
//! is asked about a position that carries the game's history (repetitions show).
//!
//! The parts, each calling only the ones after it:
//! - `session`: the threads and the message loop, and the commands about a search (`go`, `stop`).
//! - `commands`: the other commands (`uci`, `ucinewgame`, `position`, `setoption`).
//! - `parse`: reading each line the GUI sends, once, into a typed command.
//! - `clock`: the clock times of a `go`, and the time for a move they give.
//! - `text`: writing values as UCI lines.

mod clock;
mod commands;
mod parse;
mod session;
mod text;

use std::io::{self, BufRead, Write};
use std::sync::mpsc;
use std::thread;

use engine_api::Engine;

use session::{Session, read_input};

/// The program's name, for `id name` (followed by the engine's own name): a placeholder until the
/// program gets its name.
pub const NAME: &str = "Chess Engine";

/// The engine's author, for `id author`.
pub const AUTHOR: &str = "Binja";

/// Reads UCI commands from `input`, one per line, and writes the answers to `output`, asking
/// `engine` for its moves. Returns at `quit` or when the input ends (the GUI went away). Every
/// answer is flushed at once, since the GUI waits for it before it sends the next command.
/// `engine` can be any engine, also one picked while the program runs (a `Box<dyn Engine>`,
/// passed as `engine.as_mut()`).
///
/// The input is read on a thread of its own, and every search runs on another: both pass what
/// they have to the message loop as messages, so the message loop waits for messages, not for the
/// input, and reads a `stop` while a search runs. It is the only one that writes to `output`.
/// The engine is with the search thread while it searches, and comes back with its answer.
///
/// Answered: `uci` (with the engine's settings and `stop_search_flag`), `isready`, `ucinewgame`,
/// `position`, `setoption`, `go` (depth, nodes, movetime, and the clock: wtime, btime, winc, binc;
/// with the engine's reports as `info` lines, then `bestmove`), `stop` (the search returns now, or
/// no search is running) and `quit`.
/// Unknown commands, and the ones with nothing to do yet (`debug`, `register`, `ponderhit`), get
/// no answer. During a search, `isready`, `stop` and `quit` are handled at once; the other
/// commands wait and run after its `bestmove` (with `stop_search_flag` on, they stop it first).
/// When the input ends during a search, the search is waited for.
pub fn run(
    input: impl BufRead + Send,
    output: &mut impl Write,
    engine: &mut dyn Engine,
) -> io::Result<()> {
    // the mailbox: the input and search threads put messages in, the message loop takes them out
    let (sender, receiver) = mpsc::channel();
    // a second sender for the input thread; the session keeps the first for its searches
    let input_sender = sender.clone();
    let mut session = Session::new(output, engine, sender);
    // every thread started in the scope has ended when the scope returns
    thread::scope(|scope| {
        // input thread: reads the GUI's commands from stdin and sends them to the message loop
        scope.spawn(move || read_input(input, input_sender));
        // message loop (this thread): takes the messages and answers the GUI on stdout
        session.run(&receiver, scope)
    })
}
