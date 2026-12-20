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
//! Not handled here yet: a program that never answers (the read waits), and telling a move that
//! is not legal apart from no move.

use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::Position;
use engine_api::{DEFAULT_TIME, SearchLimits};

use crate::config::{EngineConfig, OptionSetting};
use crate::engines::RegistryError;
use crate::game::{Clock, Player};

/// A UCI program that plays as a [`Player`].
pub struct UciPlayer {
    /// The engine's name in the config file: the name it has in a game's record.
    name: String,
    /// The limits of each of its searches, sent with every `go`.
    limits: SearchLimits,
    /// What the program says: its output, read line by line.
    answers: Box<dyn BufRead + Send>,
    /// Where the program is told things: its input.
    commands: Box<dyn Write + Send>,
    /// The started program, or `None` for a player that only has a reader and a writer.
    process: Option<Child>,
}

impl UciPlayer {
    /// Starts the program of `config` with its arguments and does the start-up conversation with
    /// its options. `name` is the engine's name in the config file. An error when the program
    /// cannot be started, ends before it is ready, or is given an option it did not announce.
    pub fn start(
        name: &str,
        config: &EngineConfig,
        limits: SearchLimits,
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
            answers: Box::new(BufReader::new(output)),
            commands: Box::new(input),
            process: Some(process),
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
        let mut player = UciPlayer {
            name: name.to_string(),
            limits,
            answers,
            commands,
            process: None,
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
        let announced = self
            .announced_options()
            .map_err(|error| self.failed(&format!("no `uciok`: {error}")))?;
        // every option is checked before the first one is set
        for (option, _) in options {
            if !announced.contains(option) {
                return Err(self.failed(&format!("the program has no option `{option}`")));
            }
        }
        self.set_options(options)
            .map_err(|error| self.failed(&format!("no `readyok`: {error}")))
    }

    /// Sends `uci` and reads until `uciok`. Gives the names of the options the program announced
    /// on the way.
    fn announced_options(&mut self) -> io::Result<Vec<String>> {
        self.send("uci")?;
        let mut announced = Vec::new();
        loop {
            let line = self.read_line()?;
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

    /// Sends `isready` and reads until `readyok`.
    fn wait_until_ready(&mut self) -> io::Result<()> {
        self.send("isready")?;
        while self.read_line()? != "readyok" {}
        Ok(())
    }

    /// Tells the program one command: one line, handed over at once, since the program answers
    /// only what it has received.
    fn send(&mut self, command: &str) -> io::Result<()> {
        writeln!(self.commands, "{command}")?;
        self.commands.flush()
    }

    /// The program's next line, without its line ending and the spaces around it. An error when
    /// its output has ended.
    fn read_line(&mut self) -> io::Result<String> {
        let mut line = String::new();
        if self.answers.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the program's output ended",
            ));
        }
        Ok(line.trim().to_string())
    }

    /// The move text of the program's next `bestmove` line (`e2e4`, `(none)`); the lines before
    /// it are skipped. `None` when the line has no move text.
    fn best_move_text(&mut self) -> io::Result<Option<String>> {
        loop {
            let line = self.read_line()?;
            let mut words = line.split_whitespace();
            if words.next() == Some("bestmove") {
                return Ok(words.next().map(str::to_string));
            }
        }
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

    /// Tells the program a new game starts (`ucinewgame`) and waits until it is ready. A program
    /// that is gone shows at its next move.
    fn new_game(&mut self) {
        if self.send("ucinewgame").is_ok() {
            let _ = self.wait_until_ready();
        }
    }

    /// Tells the program the game so far and the clock, lets it search and gives its move: the
    /// legal move of `pos` with the text of its `bestmove`. `None` when there is no such move
    /// (`(none)`, `0000`) or the program is gone.
    fn next_move(
        &mut self,
        pos: &Position,
        start: &Position,
        moves: &[Move],
        clock: Option<Clock>,
    ) -> Option<Move> {
        self.send(&position_line(start, moves)).ok()?;
        self.send(&go_line(clock, self.limits)).ok()?;
        let text = self.best_move_text().ok()??;
        // `legal_moves` plays each move to test it, so it gets a copy it may change
        let legal = legal_moves(&mut pos.clone());
        legal
            .as_slice()
            .iter()
            .copied()
            .find(|mv| mv.to_string() == text)
    }
}

/// Ends the conversation: the program is told `quit`, its input is closed, and a started program
/// is waited for, so that no process is left behind.
impl Drop for UciPlayer {
    fn drop(&mut self) {
        let _ = self.send("quit");
        // dropping the program's input closes it
        drop(std::mem::replace(&mut self.commands, Box::new(io::sink())));
        if let Some(process) = &mut self.process {
            let _ = process.wait();
        }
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
