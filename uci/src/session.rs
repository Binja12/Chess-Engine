//! The runtime of a UCI session: the input thread, the search thread, and the main loop that
//! takes their messages one by one. It knows when things happen (a search runs or not, the
//! engine is away or back, the input ended) and handles the commands about a search: `go`,
//! `stop`, and the search's reports and answer. The other commands are in `commands.rs`.

use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::thread::Scope;

use board::moves::Move;
use board::position::Position;
use engine_api::{Engine, SearchInfo, SearchLimits};

use crate::commands::start_position;
use crate::text::{find_command, info_line, parse_limits};

/// What reaches the main loop, from the input thread and from the search thread: each variant is
/// named after the thread that sends it. `'engine` is how long the engine is borrowed for: a
/// finished search hands the engine back in its message.
pub(crate) enum Message<'engine> {
    /// Input thread → main loop: a line the GUI sent.
    InputLine(String),
    /// Input thread → main loop: the GUI's input ended, or could not be read.
    InputEnded(io::Result<()>),
    /// Search thread → main loop: a report from the running search.
    SearchReport(SearchInfo),
    /// Search thread → main loop: the search ended; the engine it searched with, and its moves,
    /// best first.
    SearchDone(&'engine mut dyn Engine, Vec<Move>),
}

/// Whether the session goes on after a message.
#[derive(PartialEq, Eq)]
enum Flow {
    /// Wait for the next message.
    Continue,
    /// The session is over: `quit`, or the input ended.
    End,
}

/// What the main loop keeps from one message to the next. `'output` is how long the output is
/// borrowed for, `'engine` the engine.
pub(crate) struct Session<'output, 'engine, W: Write> {
    /// The engine, or `None` while a search runs: the search thread has it then, and gives it
    /// back when it is done.
    pub(crate) idle_engine: Option<&'engine mut dyn Engine>,
    /// The game's position, the one the next `go` searches: the start position until a
    /// `position` command sets another. The engine keeps no game: `go` hands it this position.
    pub(crate) position: Position,
    /// Where the answers go. Only the main loop writes to it.
    pub(crate) output: &'output mut W,
    /// The sending end of the channel to the main loop, for the search threads.
    sender: Sender<Message<'engine>>,
    /// How the input ended, when it ended during a search: the session ends after the search.
    pending_input_end: Option<io::Result<()>>,
    /// The engine's run flag, shared with it: it reaches the search while the engine is away.
    run_flag: Arc<AtomicBool>,
    /// The `stop_search_flag` setting: off until `setoption` turns it on.
    pub(crate) commands_stop_search: bool,
}

/// The body of the search thread, one per `go`: engine → channel → main loop. Asks `engine` for
/// its best move in `position`, sending what the engine reports while it searches to the main
/// loop, which writes it at once as an `info` line. At the end it sends the moves, and the engine
/// with them.
fn run_search<'engine>(
    engine: &'engine mut dyn Engine,
    position: Position,
    limits: Option<SearchLimits>,
    sender: Sender<Message<'engine>>,
) {
    // search for the one best move; send each report to the main loop as it comes
    let moves = engine.get_moves_with_info(&position, 1, limits, &mut |info| {
        // if the main loop is gone, nobody is left to tell
        let _ = sender.send(Message::SearchReport(info.clone()));
    });
    // done: send the moves back, and give the engine back with them
    let _ = sender.send(Message::SearchDone(engine, moves));
}

/// The body of the input thread: GUI → `input` (stdin) → channel → main loop. Sends every line of
/// `input` to the main loop, then that the input ended, or the error that ended it. It stops
/// after a `quit` line without reading on, so that the session can end while the input is still
/// open, and when the main loop is gone.
pub(crate) fn read_input(input: impl BufRead, sender: Sender<Message<'_>>) {
    // wait for the next line from the GUI, like "go depth 5"
    for line in input.lines() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                // couldn't read: tell the main loop and stop reading
                let _ = sender.send(Message::InputEnded(Err(error)));
                return;
            }
        };
        // remember if it's `quit` now, the send below takes the line away
        let is_quit = find_command(&mut line.split_whitespace()) == Some("quit");

        // send the line to the main loop. stop reading if the main loop is gone (send failed),
        // or after `quit`
        if sender.send(Message::InputLine(line)).is_err() || is_quit {
            return;
        }
    }
    // the GUI closed the input without `quit`: tell the main loop
    let _ = sender.send(Message::InputEnded(Ok(())));
}

/// The main loop, and one method per message and per command about a search.
impl<'output, 'engine, W: Write> Session<'output, 'engine, W> {
    /// A new session, at the start position, with the engine idle.
    pub(crate) fn new(
        output: &'output mut W,
        engine: &'engine mut dyn Engine,
        sender: Sender<Message<'engine>>,
    ) -> Session<'output, 'engine, W> {
        // ask for the run flag first: the engine moves into the session below
        let run_flag = engine.run_flag();
        Session {
            idle_engine: Some(engine),
            position: start_position(),
            output,
            sender,
            pending_input_end: None,
            run_flag,
            commands_stop_search: false,
        }
    }

    /// Runs the session on the main thread until it is over (`main_loop`), then stops a search
    /// that still runs: the scope that `scope` belongs to waits for its threads, so a search left
    /// running would keep it open. `scope` is where `go` starts its search thread.
    pub(crate) fn run<'scope>(
        &mut self,
        receiver: &Receiver<Message<'engine>>,
        scope: &'scope Scope<'scope, '_>,
    ) -> io::Result<()>
    where
        'engine: 'scope,
    {
        let result = self.main_loop(receiver, scope);
        // session over: stop a search that still runs, or the scope waits for it
        self.run_flag.store(false, Ordering::Relaxed);
        result
    }

    /// The main loop: takes the messages one by one until the session is over, or writing an
    /// answer fails, flushing what each one wrote. Each message goes to the `on_...` method named
    /// after it.
    fn main_loop<'scope>(
        &mut self,
        receiver: &Receiver<Message<'engine>>,
        scope: &'scope Scope<'scope, '_>,
    ) -> io::Result<()>
    where
        'engine: 'scope,
    {
        // wait for the next message from the input or search thread, and handle it
        for message in receiver {
            let flow = match message {
                Message::InputLine(line) => self.on_input_line(&line, scope)?,
                Message::InputEnded(result) => self.on_input_ended(result)?,
                Message::SearchReport(info) => self.on_search_report(&info)?,
                Message::SearchDone(engine, moves) => self.on_search_done(engine, moves)?,
            };
            // the GUI is waiting for the answer: send it now
            self.output.flush()?;
            if flow == Flow::End {
                break;
            }
        }
        Ok(())
    }

    /// A line from the input thread: runs its command. A line without a command does nothing.
    fn on_input_line<'scope>(
        &mut self,
        line: &str,
        scope: &'scope Scope<'scope, '_>,
    ) -> io::Result<Flow>
    where
        'engine: 'scope,
    {
        // "go depth 5" → command "go", words left: "depth 5"
        let mut words = line.split_whitespace();
        let Some(command) = find_command(&mut words) else {
            // no command in the line: ignore it
            return Ok(Flow::Continue);
        };
        match command {
            "uci" => self.uci()?,
            "isready" => writeln!(self.output, "readyok")?,
            "ucinewgame" => self.new_game(),
            "position" => self.set_position(words)?,
            "setoption" => self.set_option(words)?,
            "go" => self.go(words, scope),
            "stop" => self.stop()?,
            "quit" => return Ok(Flow::End),
            // known, but nothing to do yet
            _ => {}
        }
        Ok(Flow::Continue)
    }

    /// The input ended, with `result`: the session is over, unless a search runs. Then it is
    /// over when the search is done.
    fn on_input_ended(&mut self, result: io::Result<()>) -> io::Result<Flow> {
        // no search running: end now (an error is passed on)
        if self.idle_engine.is_some() {
            return result.map(|()| Flow::End);
        }
        // a search is running: end after its bestmove
        self.pending_input_end = Some(result);
        Ok(Flow::Continue)
    }

    /// A report from the running search: written as an `info` line.
    fn on_search_report(&mut self, info: &SearchInfo) -> io::Result<Flow> {
        writeln!(self.output, "{}", info_line(info))?;
        Ok(Flow::Continue)
    }

    /// The search is done: the engine is back, and its best move is answered as `bestmove`, or
    /// `bestmove 0000` when there is no legal move. If the input ended meanwhile, the session is
    /// over.
    fn on_search_done(
        &mut self,
        engine: &'engine mut dyn Engine,
        moves: Vec<Move>,
    ) -> io::Result<Flow> {
        // the engine is back
        self.idle_engine = Some(engine);
        match moves.first() {
            Some(best_move) => writeln!(self.output, "bestmove {best_move}")?,
            // no legal move: "0000" is UCI's null move
            None => writeln!(self.output, "bestmove 0000")?,
        }
        // if the input ended during the search, the session ends now
        match self.pending_input_end.take() {
            Some(result) => result.map(|()| Flow::End),
            None => Ok(Flow::Continue),
        }
    }

    /// `go [depth N] [nodes N] [movetime MS]`: starts a search of the session's position on a
    /// thread of its own, which takes the engine with it. The run flag is set first, so the
    /// search runs. The answer comes later, as messages: see `on_search_report` and
    /// `on_search_done`.
    fn go<'line, 'scope>(
        &mut self,
        words: impl Iterator<Item = &'line str>,
        scope: &'scope Scope<'scope, '_>,
    ) where
        'engine: 'scope,
    {
        // hand the engine to the search; if a search already has it, do nothing
        let Some(engine) = self.idle_engine.take() else {
            return;
        };
        // the search gets its own copy of the position
        let position = self.position.clone();
        // "depth 5 movetime 1000" → depth 5, time 1s
        let limits = parse_limits(words);
        let sender = self.sender.clone();
        // raise the flag before the search starts, so it runs
        self.run_flag.store(true, Ordering::Relaxed);
        // start the search thread
        scope.spawn(move || run_search(engine, position, limits, sender));
    }

    /// `stop`: tells the running search to return now, through the run flag; its `bestmove`
    /// follows when it does. Without a search, says so.
    fn stop(&mut self) -> io::Result<()> {
        // the engine is here, so no search is running
        if self.idle_engine.is_some() {
            return writeln!(self.output, "info string no search is running");
        }
        // lower the flag: the search stops and sends its best move so far
        self.run_flag.store(false, Ordering::Relaxed);
        Ok(())
    }
}
