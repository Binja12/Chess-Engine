//! Where the search keeps its best line (the best moves from a node downward), or keeps none.
//!
//! The search is written once, for any `LineKeeper`, and compiled once per keeper (design choice 2
//! in VERSIONS.md):
//! - `Line` keeps the line in a fixed-size array, so it lives on the stack: one per call, like the
//!   best score, without any heap allocation (design choice 1 in VERSIONS.md);
//! - `NoLine` keeps nothing, for a search that only needs the best move.

use board::moves::Move;

/// The longest line a `Line` can hold, so also the deepest search.
pub const MAX_DEPTH: usize = 64;

/// What the search does with a node's best line. The search calls these at every node; what they
/// do, and what they cost, depends on the keeper it was compiled for.
pub trait LineKeeper {
    /// A keeper with an empty line.
    fn new() -> Self;

    /// Empties the line.
    fn clear(&mut self);

    /// Makes this line `mv` followed by `rest`: what a node keeps when `mv` becomes its best move
    /// and `rest` is the line its child found.
    fn set(&mut self, mv: Move, rest: &Self);

    /// The moves of the line, first move first.
    fn as_slice(&self) -> &[Move];
}

/// Up to `MAX_DEPTH` moves, first move first. Only the first `len` entries are used.
#[derive(Clone, Copy)]
pub struct Line {
    moves: [Move; MAX_DEPTH],
    len: usize,
}

impl LineKeeper for Line {
    /// An empty line.
    fn new() -> Line {
        Line {
            // a placeholder move: entries past `len` are never read
            moves: [Move::new(0, 0, 0); MAX_DEPTH],
            len: 0,
        }
    }

    /// Empties the line (the array is kept, only the length goes back to 0).
    fn clear(&mut self) {
        self.len = 0;
    }

    /// Makes this line `mv` followed by `rest`. The end of `rest` is dropped if it does not fit.
    fn set(&mut self, mv: Move, rest: &Line) {
        self.moves[0] = mv;
        let kept = rest.len.min(MAX_DEPTH - 1);
        self.moves[1..=kept].copy_from_slice(&rest.moves[..kept]);
        self.len = kept + 1;
    }

    /// The moves of the line, first move first.
    fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }
}

/// `Line::default()` is the same as `Line::new()`: an empty line.
impl Default for Line {
    fn default() -> Line {
        LineKeeper::new()
    }
}

/// Keeps no line. It has no fields, so it takes no memory, and every method does nothing: a
/// search compiled for `NoLine` has no line work left in it.
pub struct NoLine;

impl LineKeeper for NoLine {
    /// A keeper that holds nothing.
    fn new() -> NoLine {
        NoLine
    }

    /// Nothing to empty.
    fn clear(&mut self) {}

    /// Keeps neither `mv` nor `rest`.
    fn set(&mut self, _mv: Move, _rest: &NoLine) {}

    /// Always empty.
    fn as_slice(&self) -> &[Move] {
        &[]
    }
}
