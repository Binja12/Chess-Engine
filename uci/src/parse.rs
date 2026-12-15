//! Reading the GUI's lines: each line is parsed once, here, into a typed [`Command`] that carries
//! its arguments. Pure functions: no state, no engine, no threads. What needs the board or the
//! engine (is the FEN valid, is the move legal, does the option exist) is checked by the command
//! that runs it.

use std::fmt;
use std::iter::Peekable;
use std::str::FromStr;
use std::time::Duration;

use engine_api::{OptionKind, OptionValue, SearchLimits};

use crate::clock::Clock;

// the parser's unit tests live in parse/tests.rs
#[cfg(test)]
mod tests;

/// Every command a GUI can send (the UCI spec). A line's command is its first word from this
/// list: the words before it are skipped, as the spec asks, and the words after it are its
/// arguments, so an argument (`setoption name isready`) is never taken for a command.
const COMMANDS: [&str; 11] = [
    "uci",
    "debug",
    "isready",
    "setoption",
    "register",
    "ucinewgame",
    "position",
    "go",
    "stop",
    "ponderhit",
    "quit",
];

/// A command from the GUI, with its arguments read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// `uci`
    Uci,
    /// `isready`
    IsReady,
    /// `ucinewgame`
    UciNewGame,
    /// `position startpos|fen <FEN> [moves ...]`: where to start, and the moves to play, as the
    /// GUI wrote them (`e2e4`, `e7e8q`).
    Position {
        start: PositionStart,
        moves: Vec<String>,
    },
    /// `setoption name <name> [value <value>]`: the name and the value as written, spaces kept
    /// between words; an empty value when there is none.
    SetOption { name: String, value: String },
    /// `go [depth N] [nodes N] [movetime MS] [wtime MS] [btime MS] [winc MS] [binc MS] ...`: the
    /// limits it gives, or `None` for none, and the clock times it gives.
    Go {
        limits: Option<SearchLimits>,
        clock: Clock,
    },
    /// `stop`
    Stop,
    /// `quit`
    Quit,
    /// A known command with nothing to do yet: `debug`, `register`, `ponderhit`.
    Ignored,
}

/// Where a `position` command starts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PositionStart {
    /// `startpos`: the standard start position.
    StartPos,
    /// `fen <FEN>`: the FEN's words, joined by one space; not checked here.
    Fen(String),
}

/// A line whose command is missing an argument it needs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParseError {
    /// `position` without `startpos` or `fen`.
    MissingPositionStart,
    /// `setoption` without `name`.
    MissingOptionName,
}

/// The text of the `info string` that reports the error.
// lets `{error}` in a format string print the message
impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            ParseError::MissingPositionStart => "position needs startpos or fen",
            ParseError::MissingOptionName => "setoption needs a name",
        };
        formatter.write_str(text)
    }
}

/// The command of `line`: `Ok(None)` when the line has no command, an error when its command
/// misses an argument it needs.
pub(crate) fn parse_command(line: &str) -> Result<Option<Command>, ParseError> {
    // "go depth 5" → command "go", words left: "depth 5"
    let mut words = line.split_whitespace();
    let Some(command) = find_command(&mut words) else {
        return Ok(None);
    };
    let command = match command {
        "uci" => Command::Uci,
        "isready" => Command::IsReady,
        "ucinewgame" => Command::UciNewGame,
        // a missing argument: hand the error up
        "position" => parse_position(words)?,
        "setoption" => parse_set_option(words)?,
        "go" => parse_go(words),
        "stop" => Command::Stop,
        "quit" => Command::Quit,
        // debug, register, ponderhit: known, but nothing to do yet
        _ => Command::Ignored,
    };
    Ok(Some(command))
}

/// The command of a line: its first word that is a UCI command (the words before it are skipped).
/// `words` is left after it, at the command's arguments.
fn find_command<'line>(words: &mut impl Iterator<Item = &'line str>) -> Option<&'line str> {
    // "joho debug on" → "debug", words left: "on"
    words.find(|word| COMMANDS.contains(word))
}

/// The arguments of `position`: `startpos` or `fen <FEN>`, then the moves after `moves`. Words
/// between `startpos` and `moves` are skipped; without `moves` there are no moves.
fn parse_position<'line>(
    mut words: impl Iterator<Item = &'line str>,
) -> Result<Command, ParseError> {
    let start = match words.next() {
        // "startpos moves e2e4 e7e5"
        Some("startpos") => {
            // skip to the moves; by_ref keeps the words after `moves` in `words`
            words.by_ref().find(|&word| word == "moves");
            PositionStart::StartPos
        }
        // "fen <6 FEN words> moves e7e5"
        Some("fen") => {
            // the FEN is every word up to `moves` (take_while eats `moves` too)
            let fen = words
                .by_ref()
                .take_while(|&word| word != "moves")
                .collect::<Vec<_>>()
                .join(" ");
            PositionStart::Fen(fen)
        }
        _ => return Err(ParseError::MissingPositionStart),
    };
    // the words left are the moves, copied out so they outlive the line
    let moves = words.map(str::to_string).collect();
    Ok(Command::Position { start, moves })
}

/// The arguments of `setoption`: the name is every word after `name` up to `value`, the value
/// every word after `value`, both joined by one space. Words before `name` are skipped.
fn parse_set_option<'line>(
    mut words: impl Iterator<Item = &'line str>,
) -> Result<Command, ParseError> {
    // "setoption name Hash value 64"; names can have spaces
    if words.by_ref().find(|&word| word == "name").is_none() {
        return Err(ParseError::MissingOptionName);
    }
    // the name is every word up to `value`, the value every word after it
    let name = words
        .by_ref()
        .take_while(|&word| word != "value")
        .collect::<Vec<_>>()
        .join(" ");
    let value = words.collect::<Vec<_>>().join(" ");
    Ok(Command::SetOption { name, value })
}

/// A `go` command, from the words after `go`. Its limits are `depth`, `nodes` and `movetime` (in
/// milliseconds), or `None` when it gives none of them, so the engine uses its own limits (the
/// defaults unless `set_limits` changed them). Its clock is `wtime`, `btime`, `winc` and `binc`
/// (in milliseconds, a negative number counting as zero). A word without a number after it is
/// skipped. `movestogo` and `mate` are read with their numbers but not used. `infinite` is not
/// handled (it is a plain `go`); `ponder`, `searchmoves` and unknown words are skipped.
fn parse_go<'line>(words: impl Iterator<Item = &'line str>) -> Command {
    // "depth 5 movetime 1000"; peekable lets us look at a word before taking it
    let mut words = words.peekable();
    let mut limits = SearchLimits {
        depth: None,
        nodes: None,
        time: None,
    };
    let mut clock = Clock::default();
    while let Some(word) = words.next() {
        match word {
            "depth" => {
                if let Some(depth) = next_number(&mut words) {
                    limits.depth = Some(depth);
                }
            }
            "nodes" => {
                if let Some(nodes) = next_number(&mut words) {
                    limits.nodes = Some(nodes);
                }
            }
            "movetime" => {
                if let Some(ms) = next_number(&mut words) {
                    limits.time = Some(Duration::from_millis(ms));
                }
            }
            "wtime" => {
                if let Some(time) = next_clock_time(&mut words) {
                    clock.white_time = Some(time);
                }
            }
            "btime" => {
                if let Some(time) = next_clock_time(&mut words) {
                    clock.black_time = Some(time);
                }
            }
            "winc" => {
                if let Some(increment) = next_clock_time(&mut words) {
                    clock.white_increment = increment;
                }
            }
            "binc" => {
                if let Some(increment) = next_clock_time(&mut words) {
                    clock.black_increment = increment;
                }
            }
            // read but not used
            "movestogo" | "mate" => {
                // take the number and throw it away
                next_number::<i64>(&mut words);
            }
            // anything else is skipped
            _ => {}
        }
    }
    // no limits given: the engine uses its own
    let limits = if limits.depth.is_some() || limits.nodes.is_some() || limits.time.is_some() {
        Some(limits)
    } else {
        None
    };
    Command::Go { limits, clock }
}

/// The next word as a clock time in milliseconds, taken only if it is a number. A negative
/// number counts as zero: some GUIs send one when the clock has run out.
fn next_clock_time<'line>(
    words: &mut Peekable<impl Iterator<Item = &'line str>>,
) -> Option<Duration> {
    let ms = next_number::<i64>(words)?;
    // max(0) turns a negative number into 0; unsigned_abs makes the i64 a u64
    Some(Duration::from_millis(ms.max(0).unsigned_abs()))
}

/// The next word as a number, taken only if it is one: otherwise it stays for the next reader.
fn next_number<'line, T: FromStr>(
    words: &mut Peekable<impl Iterator<Item = &'line str>>,
) -> Option<T> {
    // look at the next word; leave it if it's not a number (T says which kind of number)
    let number = words.peek()?.parse().ok()?;
    // it is: take it
    words.next();
    Some(number)
}

/// `value` as a value for an option of this kind: a whole number from `min` to `max` for a
/// `Spin` option, `true` or `false` (in any case) for a `Check` one, or `None` when it is
/// neither.
pub(crate) fn option_value(kind: &OptionKind, value: &str) -> Option<OptionValue> {
    match *kind {
        OptionKind::Spin { min, max, .. } => {
            // not a number → None
            let number: i64 = value.parse().ok()?;
            // min to max, both included
            if (min..=max).contains(&number) {
                Some(OptionValue::Spin(number))
            } else {
                None
            }
        }
        OptionKind::Check { .. } => {
            if value.eq_ignore_ascii_case("true") {
                Some(OptionValue::Check(true))
            } else if value.eq_ignore_ascii_case("false") {
                Some(OptionValue::Check(false))
            } else {
                None
            }
        }
    }
}
