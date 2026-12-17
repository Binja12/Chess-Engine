//! The contract between an engine and whatever drives it (the UCI binary, the arena, self-play):
//! every engine implements [`Engine`], so the code above it drives any engine the same way,
//! without knowing which one it is.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use board::moves::Move;
use board::position::Position;

/// How long a search may take when nobody gave limits: 1 second per move, for every engine (the
/// time limit of `SearchLimits::default()`).
pub const DEFAULT_TIME: Duration = Duration::from_secs(1);

/// When a search has to end. Each field is one kind of limit and `None` means no limit of that
/// kind; with several, the search ends at the first one reached. No limit at all (search until
/// stopped) is every field `None`.
///
/// `SearchLimits::default()` is what an engine uses when nobody gave it limits: 1 second per move
/// ([`DEFAULT_TIME`]), no depth or node limit. Build limits from it, e.g.
/// `SearchLimits { depth: Some(5), ..SearchLimits::default() }`: the fields left out keep their
/// default (here the time), and adding a field later does not break the code that builds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchLimits {
    /// Search at most this many half-moves (plies) ahead.
    pub depth: Option<u32>,
    /// Look at most at this many positions (nodes).
    pub nodes: Option<u64>,
    /// Spend at most this long on the move (UCI `go movetime`).
    pub time: Option<Duration>,
}

/// The default limits: 1 second per move ([`DEFAULT_TIME`]), no depth or node limit.
impl Default for SearchLimits {
    fn default() -> SearchLimits {
        SearchLimits {
            depth: None,
            nodes: None,
            time: Some(DEFAULT_TIME),
        }
    }
}

/// How good a position is for the side to move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Score {
    /// In centipawns: +100 means the side to move is about a pawn better (UCI `score cp`).
    Centipawns(i32),
    /// A forced mate in this many moves (not half-moves): positive when the side to move gives
    /// it, negative when it gets mated (UCI `score mate`).
    Mate(i32),
}

/// What a search has found so far. An engine reports it while it searches, e.g. each time it
/// finishes a depth; the UCI binary prints each report as an `info` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchInfo {
    /// How many half-moves ahead it has searched.
    pub depth: u32,
    /// How good the position is for the side to move, as far as it has looked.
    pub score: Score,
    /// How many positions it has looked at so far.
    pub nodes: u64,
    /// The line it expects (the principal variation): its best move, then the best replies.
    pub pv: Vec<Move>,
}

/// A setting an engine offers, such as the size of its hash table. The UCI binary announces it
/// after `uci` as an `option` line, and passes the values a GUI sets for it to `set_option`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineOption {
    /// Its name, e.g. `Hash`; it may contain spaces.
    pub name: String,
    /// The values it takes, and its default.
    pub kind: OptionKind,
}

/// The values an option takes (the UCI option types used so far).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionKind {
    /// A whole number from `min` to `max` (UCI `type spin`), e.g. a hash size in MB.
    Spin { default: i64, min: i64, max: i64 },
    /// On or off (UCI `type check`).
    Check { default: bool },
}

/// A value for an option: a number for a `Spin` option, on or off for a `Check` one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionValue {
    /// A number, inside the option's range.
    Spin(i64),
    /// On (`true`) or off.
    Check(bool),
}

/// A chess engine: asked about a position, it answers with its best moves or its evaluation.
/// It does not keep the game: whoever drives it holds the position and passes it in every time.
/// A position reached by playing the game's moves carries their history, so the engine can see
/// repetitions.
///
/// An engine writes `name`, `run_flag`, `set_limits`, `get_moves_with_info` and `get_eval`. The
/// other methods come with the trait: `get_moves` is `get_moves_with_info` without the reports,
/// and an engine without settings or memory between games keeps the do-nothing `options`,
/// `set_option` and `new_game`.
///
/// Every engine is `Send`: whoever drives it may run its search on another thread, to stay free
/// for a `stop` while it searches.
pub trait Engine: Send {
    /// The engine's name, e.g. `Random`, for UCI `id name`.
    fn name(&self) -> &str;

    /// A handle to the engine's run flag, the one bool its searches watch: `true` means keep
    /// searching, `false` means return now. Every call gives a handle to the same bool, so the
    /// caller keeps one and can stop a search that runs on another thread, where the engine
    /// itself is out of reach.
    ///
    /// Only the caller writes the flag: `false` to stop the search that runs, and `true` again
    /// before the next search. An engine only reads it, and never raises it itself: a search that
    /// raised it on its own thread could erase a stop that arrived just before. The flag of a new
    /// engine that searches is `true`, so a caller that never stops a search never has to touch
    /// it. An engine that answers at once (the random engine) never reads it.
    fn run_flag(&self) -> Arc<AtomicBool>;

    /// The settings this engine offers. None, unless an engine has its own.
    fn options(&self) -> Vec<EngineOption> {
        Vec::new()
    }

    /// Changes the setting called `name` (one from `options`) to `value`. Whoever calls it checks
    /// the name and the value against `options` first (the UCI binary does), so an engine only
    /// gets its own settings, with values in their range. Does nothing, unless an engine has
    /// settings.
    fn set_option(&mut self, _name: &str, _value: OptionValue) {}

    /// Forgets what the engine learned from the game so far (UCI `ucinewgame`): the next position
    /// may come from another game. Does nothing, unless an engine keeps something between
    /// searches.
    fn new_game(&mut self) {}

    /// Sets the limits `get_moves` searches with when it is given none of its own. Until this is
    /// called, the engine uses the default limits (`SearchLimits::default()`: 1 second per move).
    fn set_limits(&mut self, limits: SearchLimits);

    /// The engine's `n` best moves in `pos`, best first: fewer when `pos` has fewer legal moves,
    /// and none when it has none (checkmate or stalemate). A game drawn by a rule (50 moves,
    /// repetition, insufficient material) still gets moves: ending the game is up to whoever
    /// runs the engine. `limits` bounds this search only; `None` searches with the limits from
    /// `set_limits`, or the default limits if it was never called.
    ///
    /// This is `get_moves_with_info` with the reports thrown away.
    fn get_moves(&mut self, pos: &Position, n: usize, limits: Option<SearchLimits>) -> Vec<Move> {
        self.get_moves_with_info(pos, n, limits, &mut |_| {})
    }

    /// `get_moves`, reporting what the search has found so far to `report` while it searches
    /// (e.g. once per finished depth). The last report describes the answer: its line starts with
    /// the best move.
    ///
    /// The search returns as soon as it sees the run flag (`run_flag`) at `false`, also when it
    /// was already `false` before the search started. A stopped search answers like a finished one, with its best
    /// moves so far: never an empty list when `pos` has a legal move.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move>;

    /// The engine's evaluation of `pos` in centipawns, from the side to move's point of view:
    /// +100 means the side to move is about a pawn better.
    fn get_eval(&mut self, pos: &Position) -> i32;
}
