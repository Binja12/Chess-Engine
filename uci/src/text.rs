//! The UCI text format: pure functions that read the words of a command into values, and write
//! values as the lines the GUI reads. No state, no engine, no threads.

use std::iter::Peekable;
use std::str::FromStr;
use std::time::Duration;

use engine_api::{EngineOption, OptionKind, OptionValue, Score, SearchInfo, SearchLimits};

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

/// The command of a line: its first word that is a UCI command (the words before it are skipped).
/// `words` is left after it, at the command's arguments.
pub(crate) fn find_command<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    // "joho debug on" → "debug", words left: "on"
    words.find(|word| COMMANDS.contains(word))
}

/// The UCI layer's own setting `stop_search_flag`, as an option: on or off, off by default.
pub(crate) fn stop_search_flag_option() -> EngineOption {
    EngineOption {
        name: STOP_SEARCH_FLAG.to_string(),
        kind: OptionKind::Check { default: false },
    }
}

/// The line that announces `option` after `uci`, e.g.
/// `option name Hash type spin default 16 min 1 max 1024`.
pub(crate) fn option_line(option: &EngineOption) -> String {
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
pub(crate) fn option_value(kind: &OptionKind, value: &str) -> Option<OptionValue> {
    match *kind {
        OptionKind::Spin { min, max, .. } => {
            // not a number → None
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

/// The `info` line for a report, e.g. `info depth 6 score cp 35 nodes 12000 pv e2e4 e7e5`; a
/// report without a line has no `pv`.
pub(crate) fn info_line(info: &SearchInfo) -> String {
    // "cp 35" (centipawns) or "mate 3"
    let score = match info.score {
        Score::Centipawns(centipawns) => format!("cp {centipawns}"),
        Score::Mate(moves) => format!("mate {moves}"),
    };
    let mut line = format!(
        "info depth {} score {score} nodes {}",
        info.depth, info.nodes
    );
    // the expected line goes last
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
pub(crate) fn parse_limits<'a>(words: impl Iterator<Item = &'a str>) -> Option<SearchLimits> {
    // "depth 5 movetime 1000"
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
            // clock times: read but not used yet
            "wtime" | "btime" | "winc" | "binc" | "movestogo" | "mate" => {
                next_number::<i64>(&mut words);
            }
            // anything else is skipped
            _ => {}
        }
    }
    // no limits given: the engine uses its own
    if limits.depth.is_some() || limits.nodes.is_some() || limits.time.is_some() {
        Some(limits)
    } else {
        None
    }
}

/// The next word as a number, taken only if it is one: otherwise it stays for the next reader.
fn next_number<'a, T: FromStr>(words: &mut Peekable<impl Iterator<Item = &'a str>>) -> Option<T> {
    // look at the next word; leave it if it's not a number
    let number = words.peek()?.parse().ok()?;
    // it is: take it
    words.next();
    Some(number)
}
