//! An outside UCI program as a player: the adapter of Jira B3.
//!
//! The game loop asks a [`Player`] for a move and waits. A UCI program (Stockfish, or our own
//! `uci` binary) only knows text lines on its input and output. [`UciPlayer`] translates between
//! the two, as a GUI does:
//!
//! - starting: `uci`, wait for `uciok`, one `setoption` per option, `isready`, wait for `readyok`;
//! - a new game: `ucinewgame`, `isready`, wait for `readyok`;
//! - a move: `position fen <start> moves ...` with the whole game so far, then `go` with the
//!   clock and the limits, then read until `bestmove`;
//! - the end: `quit` when the player is dropped.
//!
//! The program keeps no game between two moves: it is told the whole game before every `go`.
//!
//! A program that does not behave never hangs the arena:
//!
//! - before a game, each answer has a set time ([`READY_TIME`]); a program that is late or gone
//!   gives no player (starting) or is not ready (a new game), so no game is played;
//! - in a game, a program that does not answer runs its own clock out: the wait ends when the
//!   mover's clock is at zero. No move, for this or because the program is gone, loses the game;
//! - a `bestmove` that is a move but not a legal one is given to the loop, which scores it;
//! - a player that failed once is gone: its program is ended, and it gives no move from then on.
//!
//! The program's lines are read on a thread of their own, so that waiting for one can end.

use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use board::color::Color;
use board::movegen::legal_moves;
use board::moves::{
    BISHOP_PROMOTION, KNIGHT_PROMOTION, Move, QUEEN_PROMOTION, QUIET, ROOK_PROMOTION,
};
use board::position::Position;
use board::square::square_from_name;
use engine_api::{DEFAULT_TIME, SearchLimits};

use crate::config::{EngineConfig, OptionSetting};
use crate::engines::RegistryError;
use crate::game::{Clock, Player};

/// How long the program has for each answer before a game (`uciok`, `readyok`).
pub const READY_TIME: Duration = Duration::from_secs(15);

/// How long a program that was told `quit` has to end by itself before it is ended.
const QUIT_TIME: Duration = Duration::from_secs(1);

/// How often a program that was told `quit` is looked at while it is waited for.
const QUIT_CHECK: Duration = Duration::from_millis(5);

/// A UCI program that plays as a [`Player`].
pub struct UciPlayer {
    /// The engine's name in the config file: the name it has in a game's record.
    name: String,
    /// The limits of each of its searches, sent with every `go`.
    limits: SearchLimits,
    /// How long the program has for each answer before a game.
    ready_time: Duration,
    /// What the program says, line by line as a thread reads it. Closed when its output ended.
    answers: Receiver<String>,
    /// Where the program is told things: its input.
    commands: Box<dyn Write + Send>,
    /// The started program, or `None` for a player that only has a reader and a writer.
    process: Option<Child>,
    /// True once the program failed (it was late or its output ended): it plays no more.
    gone: bool,
}

impl UciPlayer {
    /// Starts the program of `config` with its arguments and does the start-up conversation with
    /// its options. `name` is the engine's name in the config file. An error when the program
    /// cannot be started, ends or does not answer within [`READY_TIME`] before it is ready, or
    /// is given an option it did not announce. A program that failed to start up is ended.
    pub fn start(
        name: &str,
        config: &EngineConfig,
        limits: SearchLimits,
    ) -> Result<UciPlayer, RegistryError> {
        UciPlayer::start_within(name, config, limits, READY_TIME)
    }

    /// [`UciPlayer::start`], with `ready_time` for each answer before a game instead of
    /// [`READY_TIME`].
    pub fn start_within(
        name: &str,
        config: &EngineConfig,
        limits: SearchLimits,
        ready_time: Duration,
    ) -> Result<UciPlayer, RegistryError> {
        let program = config.program();
        let mut process = Command::new(program)
            .args(config.args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| {
                RegistryError::new(
                    name,
                    &format!("cannot start {}: {error}", program.display()),
                )
            })?;
        // both are there: they were asked for as pipes just above
        let output = process.stdout.take().expect("the output is a pipe");
        let input = process.stdin.take().expect("the input is a pipe");
        let mut player = UciPlayer {
            name: name.to_string(),
            limits,
            ready_time,
            answers: read_on_a_thread(Box::new(BufReader::new(output))),
            commands: Box::new(input),
            process: Some(process),
            gone: false,
        };
        // when this fails the player is dropped here, which ends the program
        player.start_up(config.options())?;
        Ok(player)
    }

    /// The same start-up conversation over any reader and writer instead of a started program:
    /// `answers` is what the program says, `commands` is where it is told things.
    pub fn connect(
        name: &str,
        options: &[(String, OptionSetting)],
        limits: SearchLimits,
        answers: Box<dyn BufRead + Send>,
        commands: Box<dyn Write + Send>,
    ) -> Result<UciPlayer, RegistryError> {
        UciPlayer::connect_within(name, options, limits, answers, commands, READY_TIME)
    }

    /// [`UciPlayer::connect`], with `ready_time` for each answer before a game instead of
    /// [`READY_TIME`].
    pub fn connect_within(
        name: &str,
        options: &[(String, OptionSetting)],
        limits: SearchLimits,
        answers: Box<dyn BufRead + Send>,
        commands: Box<dyn Write + Send>,
        ready_time: Duration,
    ) -> Result<UciPlayer, RegistryError> {
        let mut player = UciPlayer {
            name: name.to_string(),
            limits,
            ready_time,
            answers: read_on_a_thread(answers),
            commands,
            process: None,
            gone: false,
        };
        player.start_up(options)?;
        Ok(player)
    }

    /// The id of the started program's process, or `None` for a player made with `connect`.
    pub fn process_id(&self) -> Option<u32> {
        self.process.as_ref().map(Child::id)
    }

    /// The start-up conversation: `uci` until `uciok`, then `options`, then `isready` until
    /// `readyok`. The error has the engine's name.
    fn start_up(&mut self, options: &[(String, OptionSetting)]) -> Result<(), RegistryError> {
        let announced = self.announced_options();
        let announced = self
            .or_give_up(announced)
            .map_err(|error| self.failed(&format!("no `uciok`: {error}")))?;
        // every option is checked before the first one is set
        for (option, _) in options {
            if !announced.contains(option) {
                return Err(self.failed(&format!("the program has no option `{option}`")));
            }
        }
        let ready = self.set_options(options);
        self.or_give_up(ready)
            .map_err(|error| self.failed(&format!("no `readyok`: {error}")))
    }

    /// Sends `uci` and reads until `uciok`, which has the ready time to come. Gives the names of
    /// the options the program announced on the way.
    fn announced_options(&mut self) -> io::Result<Vec<String>> {
        self.send("uci")?;
        let until = Instant::now() + self.ready_time;
        let mut announced = Vec::new();
        loop {
            let line = self.read_line(Some(until))?;
            if line == "uciok" {
                return Ok(announced);
            }
            if let Some(name) = option_name(&line) {
                announced.push(name);
            }
        }
    }

    /// Sends one `setoption` per option, in the order given, then `isready`, and reads until
    /// `readyok`.
    fn set_options(&mut self, options: &[(String, OptionSetting)]) -> io::Result<()> {
        for (name, setting) in options {
            self.send(&format!(
                "setoption name {name} value {}",
                value_text(setting)
            ))?;
        }
        self.wait_until_ready()
    }

    /// Sends `isready` and reads until `readyok`, which has the ready time to come.
    fn wait_until_ready(&mut self) -> io::Result<()> {
        self.send("isready")?;
        let until = Instant::now() + self.ready_time;
        while self.read_line(Some(until))? != "readyok" {}
        Ok(())
    }

    /// Tells the program the game so far and to search, and gives the move text of its
    /// `bestmove`, read until `until` at the latest (`None`: however long it takes).
    fn ask(
        &mut self,
        start: &Position,
        moves: &[Move],
        clock: Option<Clock>,
        until: Option<Instant>,
    ) -> io::Result<Option<String>> {
        self.send(&position_line(start, moves))?;
        self.send(&go_line(clock, self.limits))?;
        self.best_move_text(until)
    }

    /// Tells the program one command: one line, handed over at once, since the program answers
    /// only what it has received.
    fn send(&mut self, command: &str) -> io::Result<()> {
        writeln!(self.commands, "{command}")?;
        self.commands.flush()
    }

    /// The program's next line, without the spaces around it. Waits for it until `until` at the
    /// latest (`None`: however long it takes). An error when no line came in time, or when the
    /// program's output has ended.
    fn read_line(&mut self, until: Option<Instant>) -> io::Result<String> {
        let ended = || io::Error::new(io::ErrorKind::UnexpectedEof, "the program's output ended");
        let line = match until {
            None => self.answers.recv().map_err(|_| ended())?,
            Some(until) => {
                let left = until.saturating_duration_since(Instant::now());
                match self.answers.recv_timeout(left) {
                    Ok(line) => line,
                    Err(RecvTimeoutError::Timeout) => {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "the program did not answer in time",
                        ));
                    }
                    Err(RecvTimeoutError::Disconnected) => return Err(ended()),
                }
            }
        };
        Ok(line.trim().to_string())
    }

    /// The move text of the program's next `bestmove` line (`e2e4`, `(none)`), read until `until`
    /// at the latest; the lines before it are skipped. `None` when the line has no move text.
    fn best_move_text(&mut self, until: Option<Instant>) -> io::Result<Option<String>> {
        loop {
            let line = self.read_line(until)?;
            let mut words = line.split_whitespace();
            if words.next() == Some("bestmove") {
                return Ok(words.next().map(str::to_string));
            }
        }
    }

    /// Passes `result` on. When it is an error the program failed, so the player gives it up
    /// first: it is gone from now on, and a started program is ended at once.
    fn or_give_up<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        if result.is_err() {
            self.gone = true;
            if let Some(process) = &mut self.process {
                let _ = process.kill();
            }
        }
        result
    }

    /// The error of this engine with what went wrong.
    fn failed(&self, problem: &str) -> RegistryError {
        RegistryError::new(&self.name, problem)
    }
}

impl Player for UciPlayer {
    /// The engine's name in the config file.
    fn name(&self) -> &str {
        &self.name
    }

    /// Tells the program a new game starts (`ucinewgame`) and waits until it is ready, for the
    /// ready time at most. An error when it is not ready in time, or is gone.
    fn new_game(&mut self) -> Result<(), String> {
        if self.gone {
            return Err(String::from("the program is gone"));
        }
        let ready = self
            .send("ucinewgame")
            .and_then(|()| self.wait_until_ready());
        self.or_give_up(ready)
            .map_err(|error| format!("no `readyok`: {error}"))
    }

    /// Tells the program the game so far and the clock, lets it search and gives its move: the
    /// legal move of `pos` with the text of its `bestmove`, or the move that text says when it
    /// is not legal (the loop scores it). `None` when the text is no move at all (`(none)`,
    /// `0000`), when the program is gone, and when it has not answered by the time the mover's
    /// clock is at zero. A game without clocks has no such time.
    fn next_move(
        &mut self,
        pos: &Position,
        start: &Position,
        moves: &[Move],
        clock: Option<Clock>,
    ) -> Option<Move> {
        if self.gone {
            return None;
        }
        // the wait ends when the clock of the side that is asked is at zero
        let until = clock.map(|clock| {
            let left = match pos.side_to_move() {
                Color::White => clock.white_left(),
                Color::Black => clock.black_left(),
            };
            Instant::now() + left
        });
        let text = self.ask(start, moves, clock, until);
        let text = self.or_give_up(text).ok()??;
        // `legal_moves` plays each move to test it, so it gets a copy it may change
        let legal = legal_moves(&mut pos.clone());
        legal
            .as_slice()
            .iter()
            .copied()
            .find(|mv| mv.to_string() == text)
            .or_else(|| move_of_text(&text))
    }
}

/// Ends the conversation, so that no process is left behind: the program is told `quit`, its
/// input is closed, and a started program gets a short time to end by itself before it is ended.
/// A program that is gone is told nothing and is ended at once.
impl Drop for UciPlayer {
    fn drop(&mut self) {
        if !self.gone {
            let _ = self.send("quit");
        }
        // dropping the program's input closes it
        drop(std::mem::replace(&mut self.commands, Box::new(io::sink())));
        if let Some(process) = &mut self.process {
            if !self.gone {
                wait_for_the_end(process, QUIT_TIME);
            }
            // a program that has ended already is not harmed by this
            let _ = process.kill();
            let _ = process.wait();
        }
    }
}

/// Reads the lines of `answers` on a new thread and gives the end they arrive at. The thread
/// ends, and the end is closed, when the program's output ends or cannot be read.
fn read_on_a_thread(answers: Box<dyn BufRead + Send>) -> Receiver<String> {
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in answers.lines() {
            let Ok(line) = line else { break };
            // nobody listens any more: the player was dropped
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    lines
}

/// Waits until `process` has ended, for `time` at most.
fn wait_for_the_end(process: &mut Child, time: Duration) {
    let until = Instant::now() + time;
    // `Ok(None)` means it still runs
    while let Ok(None) = process.try_wait() {
        if Instant::now() >= until {
            return;
        }
        thread::sleep(QUIT_CHECK);
    }
}

/// The name of the option a program announces in `line`, e.g. `Skill Level` for
/// `option name Skill Level type spin default 20 min 0 max 20`: everything between `name` and
/// `type`. `None` when `line` announces no option.
fn option_name(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    if words.next() != Some("option") || words.next() != Some("name") {
        return None;
    }
    let name: Vec<&str> = words.take_while(|&word| word != "type").collect();
    Some(name.join(" "))
}

/// The value of an option as it is written in `setoption`: `true` / `false`, the number, or the
/// text as it is.
fn value_text(setting: &OptionSetting) -> String {
    match setting {
        OptionSetting::Check(on) => on.to_string(),
        OptionSetting::Spin(number) => number.to_string(),
        OptionSetting::Text(text) => text.clone(),
    }
}

/// The `position` line of a game that started in `start` and had `moves` played since:
/// `position fen <start> moves e2e4 e7e5`, without the word `moves` when there are none.
fn position_line(start: &Position, moves: &[Move]) -> String {
    let mut line = format!("position fen {}", start.to_fen());
    if !moves.is_empty() {
        line.push_str(" moves");
        for mv in moves {
            line.push_str(&format!(" {mv}"));
        }
    }
    line
}

/// The `go` line: the clock's four parts when the game has one, then each limit that is set
/// (`depth`, `nodes`, `movetime`), times in milliseconds. With no clock and no limit the program
/// would search forever, so it gets the default time for a move.
fn go_line(clock: Option<Clock>, limits: SearchLimits) -> String {
    let mut line = String::from("go");
    if let Some(clock) = clock {
        line.push_str(&format!(
            " wtime {} btime {} winc {} binc {}",
            milliseconds(clock.white_left()),
            milliseconds(clock.black_left()),
            milliseconds(clock.white_increment()),
            milliseconds(clock.black_increment()),
        ));
    }
    if let Some(depth) = limits.depth {
        line.push_str(&format!(" depth {depth}"));
    }
    if let Some(nodes) = limits.nodes {
        line.push_str(&format!(" nodes {nodes}"));
    }
    if let Some(time) = limits.time {
        line.push_str(&format!(" movetime {}", milliseconds(time)));
    }
    if line == "go" {
        line.push_str(&format!(" movetime {}", milliseconds(DEFAULT_TIME)));
    }
    line
}

/// `time` in whole milliseconds, rounded down.
fn milliseconds(time: Duration) -> u128 {
    time.as_millis()
}

/// The move that `text` says (`e2e5`, `a7a8q`), whatever the position: its two squares, and its
/// promotion letter when it has one. `None` when `text` is not a move at all (`xyz`, `(none)`,
/// `0000`). It is for text that is no legal move, so that the loop sees which move was tried.
fn move_of_text(text: &str) -> Option<Move> {
    let from = square_from_name(text.get(0..2)?)?;
    let to = square_from_name(text.get(2..4)?)?;
    let flag = match text.get(4..)? {
        "" => QUIET,
        "q" => QUEEN_PROMOTION,
        "r" => ROOK_PROMOTION,
        "b" => BISHOP_PROMOTION,
        "n" => KNIGHT_PROMOTION,
        _ => return None,
    };
    Some(Move::new(from, to, flag))
}
