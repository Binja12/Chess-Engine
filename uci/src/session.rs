//! The runtime of a UCI session: the input thread, the search thread, and the message loop that
//! takes their messages one by one. It knows when things happen (a search runs or not, the
//! engine is away or back, the input ended) and handles the commands about a search: `go`,
//! `stop`, and the search's reports and answer. Every other command goes through one queue: it
//! runs at once when no search runs, and after the search's `bestmove` when one does. Those
//! commands are in `commands.rs`.
//!
//! A `go` with the clock of the side to move also starts a timer thread: it waits for the move's
//! time (`clock.rs`) and then tells the message loop, which stops the search.

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::Scope;
use std::time::Duration;

use board::moves::Move;
use board::position::Position;
use engine_api::{Engine, SearchInfo, SearchLimits};

use crate::clock::Clock;
use crate::commands::start_position;
use crate::parse::{Command, ParseError, parse_command};
use crate::text::info_line;

/// What reaches the message loop, from the input, search and timer threads: each variant is
/// named after the thread that sends it. `'engine` is how long the engine is borrowed for: a
/// finished search hands the engine back in its message.
pub(crate) enum Message<'engine> {
    /// Input thread → message loop: the command of a line the GUI sent, or what that command is
    /// missing.
    InputCommand(Result<Command, ParseError>),
    /// Input thread → message loop: the GUI's input ended, or could not be read.
    InputEnded(io::Result<()>),
    /// Search thread → message loop: a report from the running search.
    SearchReport(SearchInfo),
    /// Search thread → message loop: the search ended; the engine it searched with, and its
    /// moves, best first.
    SearchDone(&'engine mut dyn Engine, Vec<Move>),
    /// Timer thread → message loop: the move's time is over for the search with this number.
    TimerExpired(u64),
}

/// Whether the session goes on after a message.
#[derive(PartialEq, Eq)]
enum Flow {
    /// Wait for the next message.
    Continue,
    /// The session is over: `quit`, or the input ended.
    End,
}

/// What the message loop keeps from one message to the next. `'output` is how long the output is
/// borrowed for, `'engine` the engine.
pub(crate) struct Session<'output, 'engine, W: Write> {
    /// The engine, or `None` while a search runs: the search thread has it then, and gives it
    /// back when it is done.
    pub(crate) idle_engine: Option<&'engine mut dyn Engine>,
    /// The game's position, the one the next `go` searches: the start position until a
    /// `position` command sets another. The engine keeps no game: `go` hands it this position.
    pub(crate) position: Position,
    /// Where the answers go. Only the message loop writes to it.
    pub(crate) output: &'output mut W,
    /// The sending end of the channel to the message loop, for the search threads.
    sender: Sender<Message<'engine>>,
    /// How the session ends, when the input ended or `quit` came during a search: it ends once no
    /// search runs and no command waits.
    pending_end: Option<io::Result<()>>,
    /// The commands to run (`uci`, `ucinewgame`, `position`, `setoption`, `go`), oldest first:
    /// every one comes through here, and `drain_queue` runs it as soon as no search runs. Empty
    /// whenever no search runs.
    queue: VecDeque<Command>,
    /// The engine's run flag, shared with it: it reaches the search while the engine is away.
    run_flag: Arc<AtomicBool>,
    /// The `stop_search_flag` setting: off until `setoption` turns it on.
    pub(crate) commands_stop_search: bool,
    /// The number of the latest search: the first is 1, and every `go` that searches counts one
    /// up. A timer carries the number of its search, so it can only stop that one.
    search_number: u64,
    /// The cancel handle of the running search's timer, or `None` without one. Dropping it wakes
    /// the timer, which then ends without a word.
    timer_cancel: Option<Sender<()>>,
}

/// The body of the search thread, one per `go`: engine → channel → message loop. Asks `engine`
/// for its best move in `position`, sending what the engine reports while it searches to the
/// message loop, which writes it at once as an `info` line. At the end it sends the moves, and
/// the engine with them.
fn run_search<'engine>(
    engine: &'engine mut dyn Engine,
    position: Position,
    limits: Option<SearchLimits>,
    sender: Sender<Message<'engine>>,
) {
    // search for the one best move; send each report to the message loop as it comes
    let moves = engine.get_moves_with_info(&position, 1, limits, &mut |info| {
        // if the message loop is gone, nobody is left to tell
        // the report is only lent to us: the message gets its own copy
        let _ = sender.send(Message::SearchReport(info.clone()));
    });
    // done: send the moves back, and give the engine back with them
    let _ = sender.send(Message::SearchDone(engine, moves));
}

/// The body of the timer thread, one per `go` on the clock: waits for `budget`, the move's time,
/// then tells the message loop that the time of search number `search_number` is over. It ends
/// early, without telling, as soon as the session drops the other end of `cancelled`: the search
/// is over, so nothing is left to stop.
fn run_timer(
    budget: Duration,
    search_number: u64,
    cancelled: Receiver<()>,
    sender: Sender<Message<'_>>,
) {
    // sleep for the budget, but wake at once when the session drops its end. Nothing is ever
    // sent on this channel: `Timeout` means the time is over, anything else means cancelled
    if cancelled.recv_timeout(budget) == Err(RecvTimeoutError::Timeout) {
        // if the message loop is gone, nobody is left to tell
        let _ = sender.send(Message::TimerExpired(search_number));
    }
}

/// The body of the input thread: GUI → `input` (stdin) → parse → channel → message loop. Sends
/// the command of every line of `input` to the message loop (a line without a command is
/// skipped), then that the input ended, or the error that ended it. It stops after `quit` without
/// reading on, so that the session can end while the input is still open, and when the message
/// loop is gone.
pub(crate) fn read_input(input: impl BufRead, sender: Sender<Message<'_>>) {
    // wait for the GUI's next line on stdin, like "go depth 5"
    for line in input.lines() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                // couldn't read: tell the message loop and stop reading
                let _ = sender.send(Message::InputEnded(Err(error)));
                return;
            }
        };
        // "go depth 5" → Go(depth 5). transpose: Ok(None) (no command) becomes None, skipped
        let Some(command) = parse_command(&line).transpose() else {
            continue;
        };
        // remember if it's `quit` now, the send below takes the command away
        let is_quit = matches!(command, Ok(Command::Quit));

        // send the command to the message loop. stop reading if the message loop is gone (send
        // failed), or after `quit`
        if sender.send(Message::InputCommand(command)).is_err() || is_quit {
            return;
        }
    }
    // the GUI closed the input without `quit`: tell the message loop
    let _ = sender.send(Message::InputEnded(Ok(())));
}

/// The message loop, and one method per message and per command about a search.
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
            pending_end: None,
            queue: VecDeque::new(),
            run_flag,
            commands_stop_search: false,
            search_number: 0,
            timer_cancel: None,
        }
    }

    /// Runs the session on the main thread until it is over (`message_loop`), then stops a search
    /// that still runs, and its timer: the scope that `scope` belongs to waits for its threads, so
    /// a search or a timer left running would keep it open. `scope` is where `go` starts its search thread.
    pub(crate) fn run<'scope>(
        &mut self,
        receiver: &Receiver<Message<'engine>>,
        scope: &'scope Scope<'scope, '_>,
    ) -> io::Result<()>
    where
        // the engine outlives the scope's threads, so a search thread can borrow it
        'engine: 'scope,
    {
        let result = self.message_loop(receiver, scope);
        // session over: stop a search that still runs, or the scope waits for it
        self.run_flag.store(false, Ordering::Relaxed);
        // and wake its timer, if it has one
        self.timer_cancel = None;
        result
    }

    /// The message loop: takes the messages one by one until the session is over, or writing an
    /// answer fails, flushing what each one wrote. Each message goes to the `on_...` method named
    /// after it.
    fn message_loop<'scope>(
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
                Message::InputCommand(command) => self.on_input_command(command, scope)?,
                Message::InputEnded(result) => self.on_input_ended(result)?,
                Message::SearchReport(info) => self.on_search_report(&info)?,
                Message::SearchDone(engine, moves) => self.on_search_done(engine, moves, scope)?,
                Message::TimerExpired(search_number) => self.on_timer_expired(search_number),
            };
            // the GUI is waiting for the answer: send it now
            self.output.flush()?;
            if flow == Flow::End {
                break;
            }
        }
        Ok(())
    }

    /// A command from the input thread. `isready`, `stop` and `quit` are handled at once, also
    /// during a search; every other command goes into the queue, which then runs what it can
    /// (`drain_queue`). A command missing an argument it needs is reported with an `info string`.
    fn on_input_command<'scope>(
        &mut self,
        command: Result<Command, ParseError>,
        scope: &'scope Scope<'scope, '_>,
    ) -> io::Result<Flow>
    where
        'engine: 'scope,
    {
        let command = match command {
            Ok(command) => command,
            // e.g. "position" alone: say what is missing
            Err(error) => {
                writeln!(self.output, "info string {error}")?;
                return Ok(Flow::Continue);
            }
        };
        match command {
            Command::IsReady => writeln!(self.output, "readyok")?,
            Command::Stop => self.stop()?,
            Command::Quit => return Ok(self.quit()),
            // known, but nothing to do yet
            Command::Ignored => {}
            // the rest always go through the queue: run now if no search runs, else after it
            command => {
                self.queue.push_back(command);
                return self.drain_queue(scope);
            }
        }
        Ok(Flow::Continue)
    }

    /// The input ended, with `result`: the session is over, unless a search runs. Then it is
    /// over when the search is done and the commands waiting for it have run.
    fn on_input_ended(&mut self, result: io::Result<()>) -> io::Result<Flow> {
        // no search running: end now (an error is passed on)
        if self.idle_engine.is_some() {
            return result.map(|()| Flow::End);
        }
        // a search is running: end after its bestmove and the waiting commands
        self.pending_end = Some(result);
        Ok(Flow::Continue)
    }

    /// A report from the running search: written as an `info` line.
    fn on_search_report(&mut self, info: &SearchInfo) -> io::Result<Flow> {
        writeln!(self.output, "{}", info_line(info))?;
        Ok(Flow::Continue)
    }

    /// The move's time is over for search number `search_number`: that search is stopped through
    /// the run flag, and its `bestmove` follows when it returns. Nothing happens when that search
    /// is over already, so a late timer never stops the search after its own.
    fn on_timer_expired(&mut self, search_number: u64) -> Flow {
        // a search is running (the engine is away), and it is the timer's own
        if self.idle_engine.is_none() && search_number == self.search_number {
            self.run_flag.store(false, Ordering::Relaxed);
        }
        Flow::Continue
    }

    /// The search is done: the engine is back, its timer is cancelled, and its best move is
    /// answered as `bestmove`, or `bestmove 0000` when there is no legal move. Then the commands that waited for it run
    /// (`drain_queue`).
    fn on_search_done<'scope>(
        &mut self,
        engine: &'engine mut dyn Engine,
        moves: Vec<Move>,
        scope: &'scope Scope<'scope, '_>,
    ) -> io::Result<Flow>
    where
        'engine: 'scope,
    {
        // the engine is back
        self.idle_engine = Some(engine);
        // dropping the handle wakes the search's timer, if it has one: nothing left to stop
        self.timer_cancel = None;
        match moves.first() {
            Some(best_move) => writeln!(self.output, "bestmove {best_move}")?,
            // no legal move: "0000" is UCI's null move
            None => writeln!(self.output, "bestmove 0000")?,
        }
        self.drain_queue(scope)
    }

    /// The only place commands run: runs the queued commands, oldest first, while no search
    /// runs. Called after each command is queued and after each search. A `go` starts a search,
    /// and the commands after it wait for that search; with `stop_search_flag` on, a command left
    /// waiting stops it. If the input ended or `quit` came during a search, the session is over
    /// once nothing runs and nothing waits.
    fn drain_queue<'scope>(&mut self, scope: &'scope Scope<'scope, '_>) -> io::Result<Flow>
    where
        'engine: 'scope,
    {
        // run them while the engine is here; a `go` takes it away
        while self.idle_engine.is_some() {
            let Some(command) = self.queue.pop_front() else {
                break;
            };
            self.run_command(command, scope)?;
        }
        // something waits for a running search: with the flag on, it stops the search
        if !self.queue.is_empty() && self.commands_stop_search {
            self.run_flag.store(false, Ordering::Relaxed);
        }
        // nothing runs and nothing waits: end now if the input ended or `quit` came
        if self.idle_engine.is_some()
            && let Some(result) = self.pending_end.take()
        {
            // Ok → end now; an error is passed on
            return result.map(|()| Flow::End);
        }
        Ok(Flow::Continue)
    }

    /// Runs one command taken from the queue: `uci`, `ucinewgame`, `position`, `setoption` or
    /// `go`. Only `drain_queue` calls it, while the engine is idle.
    fn run_command<'scope>(
        &mut self,
        command: Command,
        scope: &'scope Scope<'scope, '_>,
    ) -> io::Result<()>
    where
        'engine: 'scope,
    {
        match command {
            Command::Uci => self.uci()?,
            Command::UciNewGame => self.new_game(),
            Command::Position { start, moves } => self.set_position(start, moves)?,
            Command::SetOption { name, value } => self.set_option(&name, &value)?,
            Command::Go { limits, clock } => self.go(limits, clock, scope),
            // never queued: on_input_command handles them at once
            Command::IsReady | Command::Stop | Command::Quit | Command::Ignored => {}
        }
        Ok(())
    }

    /// `quit`: the session is over. During a search, the search is stopped first and its
    /// `bestmove` written; the commands waiting for it never run.
    fn quit(&mut self) -> Flow {
        // nothing is searching: end now
        if self.idle_engine.is_some() {
            return Flow::End;
        }
        // stop the search, drop what waits, and end after its bestmove
        self.run_flag.store(false, Ordering::Relaxed);
        self.queue.clear();
        self.pending_end = Some(Ok(()));
        Flow::Continue
    }

    /// `go`: starts a search of the session's position within `limits` (`None`: the engine's
    /// own) on a thread of its own, which takes the engine with it. The run flag is set first, so
    /// the search runs. The answer comes later, as messages: see `on_search_report` and
    /// `on_search_done`.
    ///
    /// When `clock` has the time of the side to move, and `limits` no `movetime` (which wins over
    /// the clock), the search is on the clock: a timer thread stops it when the move's time is
    /// over (`Clock::budget`), and the engine gets no time limit of its own, only the depth and
    /// nodes of `limits`.
    fn go<'scope>(
        &mut self,
        limits: Option<SearchLimits>,
        clock: Clock,
        scope: &'scope Scope<'scope, '_>,
    ) where
        'engine: 'scope,
    {
        // hand the engine to the search; if a search already has it, do nothing
        let Some(engine) = self.idle_engine.take() else {
            return;
        };
        self.search_number += 1;
        // the move's time from the clock, unless the go gave a movetime
        let has_movetime = limits.is_some_and(|limits| limits.time.is_some());
        let budget = if has_movetime {
            None
        } else {
            clock.budget(self.position.side_to_move())
        };
        // on the clock, the timer is the time limit: the engine gets none of its own
        let limits = match budget {
            Some(_) => Some(SearchLimits {
                depth: limits.and_then(|limits| limits.depth),
                nodes: limits.and_then(|limits| limits.nodes),
                time: None,
            }),
            None => limits,
        };
        // the search gets its own copy of the position
        let position = self.position.clone();
        let sender = self.sender.clone();
        // raise the flag before the search starts, so it runs
        self.run_flag.store(true, Ordering::Relaxed);
        // start the search thread; `move` hands it the engine, position, limits and sender
        scope.spawn(move || run_search(engine, position, limits, sender));
        // on the clock: start the timer too, and keep the handle that cancels it
        if let Some(budget) = budget {
            let (cancel, cancelled) = mpsc::channel();
            self.timer_cancel = Some(cancel);
            let search_number = self.search_number;
            let sender = self.sender.clone();
            scope.spawn(move || run_timer(budget, search_number, cancelled, sender));
        }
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
