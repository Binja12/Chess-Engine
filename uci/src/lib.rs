//! The UCI protocol (Universal Chess Interface): how chess GUIs such as Cute Chess, and
//! lichess-bot, talk to an engine, one text command per line in, one answer per line out.
//! [`run`] reads the commands and answers them with any [`Engine`]; the `uci` binary (main.rs)
//! runs it on stdin and stdout.
//!
//! The UCI layer holds the game: `position` sets up a position and plays its moves, so the engine
//! is asked about a position that carries the game's history (repetitions show).

use std::io::{self, BufRead, Write};
use std::iter::Peekable;
use std::str::FromStr;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use board::movegen::legal_moves;
use board::position::{Position, START_FEN};
use engine_api::{Engine, EngineOption, OptionKind, OptionValue, Score, SearchInfo, SearchLimits};

/// The program's name, for `id name` (followed by the engine's own name): a placeholder until the
/// program gets its name.
pub const NAME: &str = "Chess Engine";

/// The engine's author, for `id author`.
pub const AUTHOR: &str = "Binja";

/// The UCI layer's own setting, announced after the engine's: whether a command that arrives
/// during a search stops it and then runs (on), or is dropped (off, the default).
const STOP_SEARCH_FLAG: &str = "stop_search_flag";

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

/// What the UCI layer keeps from one command to the next.
struct Session {
    /// The game's position, the one the next `go` searches: the start position until a
    /// `position` command sets another. The engine keeps no game: `go` hands it this position.
    position: Position,
    /// The `stop_search_flag` setting: off until `setoption` turns it on.
    stop_search_flag: bool,
}

/// What reaches the main loop.
enum Message {
    /// A line of input.
    Line(String),
    /// The input ended, or could not be read.
    InputEnded(io::Result<()>),
}

/// Reads UCI commands from `input`, one per line, and writes the answers to `output`, asking
/// `engine` for its moves. Returns at `quit` or when the input ends (the GUI went away). Every
/// answer is flushed at once, since the GUI waits for it before it sends the next command.
/// `engine` can be any engine, also one picked while the program runs (a `Box<dyn Engine>`,
/// passed as `engine.as_mut()`).
///
/// The input is read on a thread of its own, which passes every line to the main loop as a
/// message: the main loop waits for messages, not for the input, so that other threads can reach
/// it too. It is the only one that writes to `output`.
///
/// Answered: `uci` (with the engine's settings and `stop_search_flag`), `isready`, `ucinewgame`,
/// `position`, `setoption`, `go` (depth, nodes, movetime; with the engine's reports as `info`
/// lines), `stop` (no search is running) and `quit`. Unknown commands, and the ones with nothing
/// to do yet (`debug`, `register`, `ponderhit`), get no answer.
pub fn run(
    input: impl BufRead + Send,
    output: &mut impl Write,
    engine: &mut dyn Engine,
) -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    // every thread started in the scope has ended when the scope returns
    thread::scope(|scope| {
        scope.spawn(move || read_input(input, sender));
        let mut session = Session::new();
        for message in receiver {
            let line = match message {
                Message::Line(line) => line,
                Message::InputEnded(result) => return result,
            };
            let mut words = line.split_whitespace();
            let Some(command) = command(&mut words) else {
                continue;
            };
            match command {
                "uci" => {
                    writeln!(output, "id name {NAME} ({})", engine.name())?;
                    writeln!(output, "id author {AUTHOR}")?;
                    for option in engine.options() {
                        writeln!(output, "{}", option_line(&option))?;
                    }
                    writeln!(output, "{}", option_line(&stop_search_flag_option()))?;
                    writeln!(output, "uciok")?;
                }
                "isready" => writeln!(output, "readyok")?,
                "ucinewgame" => session.new_game(engine),
                "position" => session.set_position(words, output)?,
                "setoption" => session.set_option(words, output, engine)?,
                "go" => session.go(words, output, engine)?,
                // the loop does not read a command while a search runs, so none is running here
                "stop" => writeln!(output, "info string no search is running")?,
                "quit" => break,
                // known, but nothing to do yet
                _ => {}
            }
            output.flush()?;
        }
        Ok(())
    })
}

/// The input thread: sends every line of `input` to the main loop, then that the input ended, or
/// the error that ended it. It stops after a `quit` line without reading on, so that the session
/// can end while the input is still open, and when the main loop is gone.
fn read_input(input: impl BufRead, sender: Sender<Message>) {
    for line in input.lines() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                let _ = sender.send(Message::InputEnded(Err(error)));
                return;
            }
        };
        let quit = command(&mut line.split_whitespace()) == Some("quit");
        if sender.send(Message::Line(line)).is_err() || quit {
            return;
        }
    }
    let _ = sender.send(Message::InputEnded(Ok(())));
}

/// The command of a line: its first word that is a UCI command (the words before it are skipped).
/// `words` is left after it, at the command's arguments.
fn command<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    words.find(|word| COMMANDS.contains(word))
}

/// The commands that use what the session keeps. The other commands are plain functions below.
impl Session {
    /// A new session, at the start position.
    fn new() -> Session {
        Session {
            position: start_position(),
            stop_search_flag: false,
        }
    }

    /// `ucinewgame`: back to the start position, and the engine forgets the old game.
    fn new_game(&mut self, engine: &mut dyn Engine) {
        self.position = start_position();
        engine.new_game();
    }

    /// `position startpos [moves ...]` or `position fen <FEN> [moves ...]`: sets the session's
    /// position to the start position or to the FEN, then plays the moves (UCI text such as
    /// `e2e4` or `e7e8q`). A position that cannot be read keeps the old one; a move that is not
    /// legal keeps the moves before it and drops the rest. Both are reported with an
    /// `info string`.
    fn set_position<'a>(
        &mut self,
        mut words: impl Iterator<Item = &'a str>,
        output: &mut impl Write,
    ) -> io::Result<()> {
        let mut new_position = match words.next() {
            Some("startpos") => {
                // skip anything up to `moves`
                words.by_ref().find(|&word| word == "moves");
                start_position()
            }
            Some("fen") => {
                // the FEN is every word up to `moves`
                let fen = words
                    .by_ref()
                    .take_while(|&word| word != "moves")
                    .collect::<Vec<_>>()
                    .join(" ");
                match Position::from_fen(&fen) {
                    Ok(pos) => pos,
                    Err(error) => {
                        writeln!(output, "info string invalid FEN {fen:?}: {error}")?;
                        return Ok(());
                    }
                }
            }
            _ => {
                writeln!(output, "info string position needs startpos or fen")?;
                return Ok(());
            }
        };
        for text in words {
            let legal = legal_moves(&mut new_position);
            let Some(&mv) = legal.as_slice().iter().find(|mv| mv.to_string() == text) else {
                writeln!(
                    output,
                    "info string {text} is not a legal move here: it and the moves after it are \
                     ignored"
                )?;
                break;
            };
            new_position.make_move(mv);
        }
        self.position = new_position;
        Ok(())
    }

    /// `go [depth N] [nodes N] [movetime MS]`: asks `engine` for its best move in the session's
    /// position and answers `bestmove`, or `bestmove 0000` when there is no legal move. What the
    /// engine reports while it searches is written at once, one `info` line per report, so a GUI
    /// can show the search as it goes. The engine's run flag is set first, so the search runs.
    fn go<'a>(
        &self,
        words: impl Iterator<Item = &'a str>,
        output: &mut impl Write,
        engine: &mut dyn Engine,
    ) -> io::Result<()> {
        let limits = parse_limits(words);
        // a report cannot return an error, so the first one is kept for after the search
        let mut write_error = None;
        engine.run_flag().store(true, Ordering::Relaxed);
        let best = engine.get_moves_with_info(&self.position, 1, limits, &mut |info| {
            if write_error.is_none() {
                let written = writeln!(output, "{}", info_line(info)).and_then(|()| output.flush());
                write_error = written.err();
            }
        });
        if let Some(error) = write_error {
            return Err(error);
        }
        match best.first() {
            Some(mv) => writeln!(output, "bestmove {mv}"),
            None => writeln!(output, "bestmove 0000"),
        }
    }

    /// `setoption name <name> [value <value>]`: `stop_search_flag` is the UCI layer's own setting
    /// and is kept here; any other setting is checked against the engine's `options`, then passed
    /// to the engine's `set_option` under the engine's own spelling of the name. Names may contain
    /// spaces and are matched in any case, as the UCI spec asks. An unknown name, or a value that
    /// does not fit the setting, changes nothing and is reported with an `info string`.
    fn set_option<'a>(
        &mut self,
        mut words: impl Iterator<Item = &'a str>,
        output: &mut impl Write,
        engine: &mut dyn Engine,
    ) -> io::Result<()> {
        if words.by_ref().find(|&word| word == "name").is_none() {
            return writeln!(output, "info string setoption needs a name");
        }
        // the name is every word up to `value`, the value every word after it
        let name = words
            .by_ref()
            .take_while(|&word| word != "value")
            .collect::<Vec<_>>()
            .join(" ");
        let value = words.collect::<Vec<_>>().join(" ");
        let own = stop_search_flag_option();
        let options = engine.options();
        let is_own = own.name.eq_ignore_ascii_case(&name);
        let option = if is_own {
            &own
        } else {
            let Some(option) = options
                .iter()
                .find(|option| option.name.eq_ignore_ascii_case(&name))
            else {
                return writeln!(output, "info string there is no option called {name:?}");
            };
            option
        };
        match option_value(&option.kind, &value) {
            Some(OptionValue::Check(on)) if is_own => {
                self.stop_search_flag = on;
                Ok(())
            }
            Some(value) => {
                engine.set_option(&option.name, value);
                Ok(())
            }
            None => writeln!(
                output,
                "info string {value:?} is not a value for option {}",
                option.name
            ),
        }
    }
}

/// The UCI layer's own setting `stop_search_flag`, as an option: on or off, off by default.
fn stop_search_flag_option() -> EngineOption {
    EngineOption {
        name: STOP_SEARCH_FLAG.to_string(),
        kind: OptionKind::Check { default: false },
    }
}

/// The line that announces `option` after `uci`, e.g.
/// `option name Hash type spin default 16 min 1 max 1024`.
fn option_line(option: &EngineOption) -> String {
    match &option.kind {
        OptionKind::Spin { default, min, max } => format!(
            "option name {} type spin default {default} min {min} max {max}",
            option.name
        ),
        OptionKind::Check { default } => {
            format!("option name {} type check default {default}", option.name)
        }
    }
}

/// `value` as a value for an option of this kind: a whole number from `min` to `max` for a
/// `Spin` option, `true` or `false` (in any case) for a `Check` one, or `None` when it is
/// neither.
fn option_value(kind: &OptionKind, value: &str) -> Option<OptionValue> {
    match *kind {
        OptionKind::Spin { min, max, .. } => {
            let number: i64 = value.parse().ok()?;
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

/// The standard start position.
fn start_position() -> Position {
    Position::from_fen(START_FEN).expect("the start FEN is valid")
}

/// The `info` line for a report, e.g. `info depth 6 score cp 35 nodes 12000 pv e2e4 e7e5`; a
/// report without a line has no `pv`.
fn info_line(info: &SearchInfo) -> String {
    let score = match info.score {
        Score::Centipawns(centipawns) => format!("cp {centipawns}"),
        Score::Mate(moves) => format!("mate {moves}"),
    };
    let mut line = format!(
        "info depth {} score {score} nodes {}",
        info.depth, info.nodes
    );
    if !info.pv.is_empty() {
        let pv: Vec<String> = info.pv.iter().map(|mv| mv.to_string()).collect();
        line = format!("{line} pv {}", pv.join(" "));
    }
    line
}

/// The limits a `go` command gives: `depth`, `nodes` and `movetime` (in milliseconds), or `None`
/// when it gives none of them, so the engine uses its own limits (the defaults unless
/// `set_limits` changed them). A limit without a number after it is skipped. The clock times
/// (`wtime`, `btime`, `winc`, `binc`, `movestogo`) and `mate` are read with their numbers but
/// not used yet: how a clock becomes a limit is still open. `infinite` needs `stop` (CE-92), so
/// it is not handled yet either; `ponder`, `searchmoves` and unknown words are skipped.
fn parse_limits<'a>(words: impl Iterator<Item = &'a str>) -> Option<SearchLimits> {
    let mut words = words.peekable();
    let mut limits = SearchLimits {
        depth: None,
        nodes: None,
        time: None,
    };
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
            "wtime" | "btime" | "winc" | "binc" | "movestogo" | "mate" => {
                next_number::<i64>(&mut words);
            }
            _ => {}
        }
    }
    if limits.depth.is_some() || limits.nodes.is_some() || limits.time.is_some() {
        Some(limits)
    } else {
        None
    }
}

/// The next word as a number, taken only if it is one: otherwise it stays for the next reader.
fn next_number<'a, T: FromStr>(words: &mut Peekable<impl Iterator<Item = &'a str>>) -> Option<T> {
    let number = words.peek()?.parse().ok()?;
    words.next();
    Some(number)
}
