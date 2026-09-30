//! The contract between an engine and whatever drives it (the UCI binary, the arena, self-play):
//! every engine implements [`Engine`], so the code above it drives any engine the same way,
//! without knowing which one it is.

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
/// An engine writes `name`, `set_limits`, `get_moves` and `get_eval`. The other methods come
/// with the trait: an engine without settings or memory between games keeps the do-nothing
/// `options`, `set_option` and `new_game`.
pub trait Engine {
    /// The engine's name, e.g. `Random`, for UCI `id name`.
    fn name(&self) -> &str;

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
    fn get_moves(&mut self, pos: &Position, n: usize, limits: Option<SearchLimits>) -> Vec<Move>;

    /// The engine's evaluation of `pos` in centipawns, from the side to move's point of view:
    /// +100 means the side to move is about a pawn better.
    fn get_eval(&mut self, pos: &Position) -> i32;
}
