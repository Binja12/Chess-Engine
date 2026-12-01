//! `Line`: a line of moves (the best moves from a node downward), kept in a fixed-size array so it
//! lives on the stack. The search keeps one per call, like its best score, without any heap
//! allocation (design choice 1 in VERSIONS.md).

use board::moves::Move;

/// The longest line a `Line` can hold, so also the deepest search.
pub const MAX_DEPTH: usize = 64;

/// Up to `MAX_DEPTH` moves, first move first. Only the first `len` entries are used.
#[derive(Clone, Copy)]
pub struct Line {
    moves: [Move; MAX_DEPTH],
    len: usize,
}

impl Line {
    /// An empty line.
    pub fn new() -> Line {
        Line {
            // a placeholder move: entries past `len` are never read
            moves: [Move::new(0, 0, 0); MAX_DEPTH],
            len: 0,
        }
    }

    /// Empties the line (the array is kept, only the length goes back to 0).
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Makes this line `mv` followed by `rest`: what a node keeps when `mv` becomes its best move
    /// and `rest` is the line its child found. The end of `rest` is dropped if it does not fit.
    pub fn set(&mut self, mv: Move, rest: &Line) {
        self.moves[0] = mv;
        let kept = rest.len.min(MAX_DEPTH - 1);
        self.moves[1..=kept].copy_from_slice(&rest.moves[..kept]);
        self.len = kept + 1;
    }

    /// The moves of the line, first move first.
    pub fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }
}

/// `Line::default()` is the same as `Line::new()`: an empty line.
impl Default for Line {
    fn default() -> Line {
        Line::new()
    }
}
