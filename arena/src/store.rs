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

/// One played game: who played, from which opening, the moves, and how it ended.
#[derive(Clone, Debug)]
pub struct GameRecord {
    /// The name of the engine that played White.
    white: String,
    /// The name of the engine that played Black.
    black: String,
    /// The opening the game started from.
    opening: Opening,
    /// The moves the engines played after the opening, in order.
    moves: Vec<Move>,
    /// How the game ended.
    result: GameResult,
    /// Why the game ended.
    reason: Reason,
    /// The clocks the game was played with, or `None` for a game without clocks.
    time_control: Option<TimeControl>,
    /// The time each move of `moves` took, in the same order.
    move_times: Vec<Duration>,
}

impl GameRecord {
    /// The record of a game between `white` and `black` from `opening`, in which the engines
    /// played `moves` and which ended in `result` because of `reason`.
    pub fn new(
        white: &str,
        black: &str,
        opening: Opening,
        moves: Vec<Move>,
        result: GameResult,
        reason: Reason,
    ) -> GameRecord {
        GameRecord {
            white: white.to_string(),
            black: black.to_string(),
            opening,
            moves,
            result,
            reason,
            time_control: None,
            move_times: Vec::new(),
        }
    }

    /// The same record with its times: the clocks the game was played with (`None` without
    /// clocks) and the time each of its moves took, one per move of `moves` and in their order.
    pub fn timed(self, time_control: Option<TimeControl>, move_times: Vec<Duration>) -> GameRecord {
        GameRecord {
            time_control,
            move_times,
            ..self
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

    /// The moves the engines played after the opening, in order.
    pub fn moves(&self) -> &[Move] {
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

    /// The time each move of `moves` took, from asking the player to its answer: one per move,
    /// in the same order. With the time control, this gives what every clock showed after every
    /// move.
    pub fn move_times(&self) -> &[Duration] {
        &self.move_times
    }
}

/// Keeps played games. One implementation per place to keep them (files now, a database later):
/// whoever saves a game does not know where it goes.
pub trait Store {
    /// Adds `game` to the kept games. Games are only ever added: nothing is changed or removed.
    fn save_game(&mut self, game: &GameRecord) -> Result<(), StoreError>;

    /// All kept games, in the order they were saved.
    fn games(&self) -> Result<Vec<GameRecord>, StoreError>;
}

/// Why a game could not be saved or read back.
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
