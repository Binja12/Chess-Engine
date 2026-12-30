//! A played game as it is kept, and the contract for keeping games.

use std::fmt;
use std::time::Duration;

use board::moves::Move;

use crate::game::TimeControl;
use crate::openings::Opening;

/// How a game ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameResult {
    WhiteWins,
    BlackWins,
    Draw,
}

/// Why a game ended (the endings of Jira B1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Checkmate,
    Stalemate,
    FiftyMoves,
    Repetition,
    InsufficientMaterial,
    /// An engine answered with a move that is not legal: it loses.
    IllegalMove,
    /// An engine answered with no move while it had legal ones: it loses.
    NoMove,
    /// An engine's clock ran out before its move arrived: it loses.
    Timeout,
}

/// One move a player played in a game, with its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayedMove {
    /// The move.
    mv: Move,
    /// The time the player took for it, from being asked to its answer.
    used: Duration,
    /// What the player's clock showed after the move, its increment added. `None` in a game
    /// without clocks.
    left: Option<Duration>,
}

impl PlayedMove {
    /// The move `mv`, which took its player `used`, and after which the player's clock showed
    /// `left` (`None` in a game without clocks).
    pub fn new(mv: Move, used: Duration, left: Option<Duration>) -> PlayedMove {
        PlayedMove { mv, used, left }
    }

    /// The move.
    pub fn mv(&self) -> Move {
        self.mv
    }

    /// The time the player took for the move, from being asked to its answer.
    pub fn used(&self) -> Duration {
        self.used
    }

    /// What the player's clock showed after the move, its increment added. `None` in a game
    /// without clocks.
    pub fn left(&self) -> Option<Duration> {
        self.left
    }
}

/// One played game: who played, from which opening, the moves, and how it ended.
#[derive(Clone, Debug)]
pub struct GameRecord {
    /// The name of the engine that played White.
    white: String,
    /// The name of the engine that played Black.
    black: String,
    /// The opening the game started from.
    opening: Opening,
    /// The clocks the game was played with, or `None` for a game without clocks.
    time_control: Option<TimeControl>,
    /// The moves the engines played after the opening, in order, each with its time.
    moves: Vec<PlayedMove>,
    /// How the game ended.
    result: GameResult,
    /// Why the game ended.
    reason: Reason,
}

impl GameRecord {
    /// The record of a game between `white` and `black` from `opening` with the clocks of
    /// `time_control` (`None` without clocks), in which the engines played `moves` and which
    /// ended in `result` because of `reason`.
    pub fn new(
        white: &str,
        black: &str,
        opening: Opening,
        time_control: Option<TimeControl>,
        moves: Vec<PlayedMove>,
        result: GameResult,
        reason: Reason,
    ) -> GameRecord {
        GameRecord {
            white: white.to_string(),
            black: black.to_string(),
            opening,
            time_control,
            moves,
            result,
            reason,
        }
    }

    /// The name of the engine that played White.
    pub fn white(&self) -> &str {
        &self.white
    }

    /// The name of the engine that played Black.
    pub fn black(&self) -> &str {
        &self.black
    }

    /// The opening the game started from.
    pub fn opening(&self) -> &Opening {
        &self.opening
    }

    /// The moves the engines played after the opening, in order, each with the time it took and
    /// what its player's clock showed after it.
    pub fn moves(&self) -> &[PlayedMove] {
        &self.moves
    }

    /// How the game ended.
    pub fn result(&self) -> GameResult {
        self.result
    }

    /// Why the game ended.
    pub fn reason(&self) -> Reason {
        self.reason
    }

    /// The clocks the game was played with, or `None` for a game without clocks.
    pub fn time_control(&self) -> Option<TimeControl> {
        self.time_control
    }
}

/// The number of a kept match: 1, 2, 3 ... in the order the matches were started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MatchId(i64);

impl MatchId {
    /// The id with this number.
    pub fn new(number: i64) -> MatchId {
        MatchId(number)
    }

    /// The number.
    pub fn number(&self) -> i64 {
        self.0
    }
}

impl fmt::Display for MatchId {
    /// Writes the number alone.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The number of a kept game: 1, 2, 3 ... in the order of saving, over all matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GameId(i64);

impl GameId {
    /// The id with this number.
    pub fn new(number: i64) -> GameId {
        GameId(number)
    }

    /// The number.
    pub fn number(&self) -> i64 {
        self.0
    }
}

impl fmt::Display for GameId {
    /// Writes the number alone.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What is kept about a match besides its games.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchInfo {
    /// The name of the match type (`heu`).
    match_type: String,
    /// The name of the first engine. Two games in a row share an opening, and it is White in the
    /// first of them.
    engine_a: String,
    /// The name of the second engine. An engine can play itself.
    engine_b: String,
    /// How many games were planned. A match that was stopped has fewer.
    games: usize,
    /// The seed its openings were drawn with, or `None` when none were drawn.
    seed: Option<u64>,
}

impl MatchInfo {
    /// A match of the type `match_type` between `engine_a` and `engine_b`, planned with `games`
    /// games, its openings drawn with `seed` (`None` when none are drawn).
    pub fn new(
        match_type: &str,
        engine_a: &str,
        engine_b: &str,
        games: usize,
        seed: Option<u64>,
    ) -> MatchInfo {
        MatchInfo {
            match_type: match_type.to_string(),
            engine_a: engine_a.to_string(),
            engine_b: engine_b.to_string(),
            games,
            seed,
        }
    }

    /// The name of the match type.
    pub fn match_type(&self) -> &str {
        &self.match_type
    }

    /// The name of the first engine.
    pub fn engine_a(&self) -> &str {
        &self.engine_a
    }

    /// The name of the second engine.
    pub fn engine_b(&self) -> &str {
        &self.engine_b
    }

    /// How many games were planned.
    pub fn games(&self) -> usize {
        self.games
    }

    /// The seed its openings were drawn with, or `None` when none were drawn.
    pub fn seed(&self) -> Option<u64> {
        self.seed
    }
}

/// Keeps matches and their games. One implementation per place to keep them: whoever saves a
/// game does not know where it goes.
pub trait Store {
    /// Adds a match, still without games, and gives its id.
    fn new_match(&mut self, info: &MatchInfo) -> Result<MatchId, StoreError>;

    /// Adds `game` to the match `id` and gives the game's own id. An error when there is no such
    /// match. Games are only ever added: nothing is changed or removed.
    fn save_game(&mut self, id: MatchId, game: &GameRecord) -> Result<GameId, StoreError>;

    /// What is kept about the match `id`. An error when there is no such match.
    fn match_info(&self, id: MatchId) -> Result<MatchInfo, StoreError>;

    /// The games of the match `id`, in the order they were saved. An error when there is no such
    /// match.
    fn match_games(&self, id: MatchId) -> Result<Vec<GameRecord>, StoreError>;

    /// The game `id`. An error when there is no such game.
    fn game(&self, id: GameId) -> Result<GameRecord, StoreError>;

    /// All kept games of all matches, in the order they were saved.
    fn games(&self) -> Result<Vec<GameRecord>, StoreError>;
}

/// Why a match or a game could not be saved or read back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreError {
    /// What went wrong.
    problem: String,
}

impl StoreError {
    /// The error with what went wrong.
    pub fn new(problem: &str) -> StoreError {
        StoreError {
            problem: problem.to_string(),
        }
    }
}

impl fmt::Display for StoreError {
    /// Writes the error as `storage: ...`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "storage: {}", self.problem)
    }
}
