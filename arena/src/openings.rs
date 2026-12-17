//! Openings: where a game starts, and the contract for reading them from a file's text.

use std::fmt;

use board::moves::Move;
use board::position::Position;

use crate::rng::Rng;

/// Where the opening book is downloaded from when the file named in the config is missing.
pub const BOOK_URL: &str =
    "https://github.com/official-stockfish/books/raw/master/8moves_v3.pgn.zip";

/// One opening: a start position and the moves played from it before the engines take over.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    /// The position the opening's moves start from.
    start: Position,
    /// The opening's moves, in order. Empty when the game starts in `start` itself.
    moves: Vec<Move>,
}

impl Opening {
    /// The opening that plays `moves` from `start`.
    pub fn new(start: Position, moves: Vec<Move>) -> Opening {
        Opening { start, moves }
    }

    /// The position the opening's moves start from.
    pub fn start(&self) -> &Position {
        &self.start
    }

    /// The opening's moves, in order.
    pub fn moves(&self) -> &[Move] {
        &self.moves
    }
}

/// `count` different openings of `openings`, picked at random and in random order: every opening
/// has the same chance to be picked, and to come first. The same `seed` always picks the same
/// ones. `None` when `openings` has fewer than `count`.
pub fn draw(openings: &[Opening], count: usize, seed: u64) -> Option<Vec<Opening>> {
    if count > openings.len() {
        return None;
    }
    let mut rng = Rng::new(seed);
    // shuffle the places, not the openings: each step brings a random one of the places not
    // picked yet to the next spot
    let mut places: Vec<usize> = (0..openings.len()).collect();
    for i in 0..count {
        let j = i + rng.below(places.len() - i);
        places.swap(i, j);
    }
    let drawn = places[..count].iter().map(|&place| openings[place].clone());
    Some(drawn.collect())
}

/// Reads openings from the text of an opening file. One implementation per file format (PGN, a
/// list of FENs, ...): whoever uses the openings does not know which format they came from.
///
/// A reader gets the text, not a path: opening the file is not its job.
pub trait OpeningReader {
    /// Every opening in `text`, in the order of the file. Text without any opening gives an
    /// empty list. The first opening that cannot be read is an error, and no openings are given.
    fn read(&self, text: &str) -> Result<Vec<Opening>, OpeningError>;
}

/// Why an opening file could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpeningError {
    /// Which opening of the file is wrong, counted from 1.
    opening: usize,
    /// What is wrong with it.
    problem: String,
}

impl OpeningError {
    /// The error of opening number `opening` (counted from 1), with what is wrong with it.
    pub fn new(opening: usize, problem: &str) -> OpeningError {
        OpeningError {
            opening,
            problem: problem.to_string(),
        }
    }

    /// Which opening of the file is wrong, counted from 1.
    pub fn opening(&self) -> usize {
        self.opening
    }
}

impl fmt::Display for OpeningError {
    /// Writes the error as `opening 12: ...`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "opening {}: {}", self.opening, self.problem)
    }
}
