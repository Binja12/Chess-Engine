//! The UCI output format: pure functions that write values as the lines the GUI reads. No state,
//! no engine, no threads. Reading the GUI's lines is in `parse.rs`.

use engine_api::{EngineOption, OptionKind, Score, SearchInfo};

/// The UCI layer's own setting, announced after the engine's: whether a command that arrives
/// during a search stops it and then runs (on), or waits for the search to end (off, the default).
const STOP_SEARCH_FLAG: &str = "stop_search_flag";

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
        // each move as text, like e2e4
        let pv: Vec<String> = info.pv.iter().map(|mv| mv.to_string()).collect();
        line = format!("{line} pv {}", pv.join(" "));
    }
    line
}
