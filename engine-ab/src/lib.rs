//! Engine A: alpha-beta search with a material evaluation.
//!
//! - `lib.rs` (this file): the engine itself, and how it answers the `Engine` trait.
//! - `search`: the search it plays with.
//! - `control`: what can stop a search.
//! - `eval`: the evaluation.
//! - `minimax`: plain minimax, the reference of the equivalence tests.
//! - `line`: where a search keeps its best line.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use board::moves::Move;
use board::position::Position;
use engine_api::{Engine, SearchInfo, SearchLimits};

mod control;
mod eval;
mod minimax;
mod search;

// where the search keeps its best line (Line) or keeps none (NoLine), in line.rs
// public so the tests can call `minmax`, which names a `LineKeeper`
pub mod line;
use line::{Line, NoLine};

/// The score of a checkmate, far above any material score: being mated is -MATE.
const MATE: i32 = 1_000_000;

/// Worse than any real score, the starting point when looking for a maximum. It is not i32::MIN,
/// because -i32::MIN does not fit in an i32.
const INFINITY: i32 = 2_000_000;

/// Engine A: picks its moves by searching the game tree and scoring positions by material.
pub struct AbEngine {
    /// The limits from `set_limits`, the default ones until it is called.
    limits: SearchLimits,
    /// `true` while a search may go on. Only the caller writes it: `false` to stop a search,
    /// `true` again before the next one. The engine only reads it.
    run_flag: Arc<AtomicBool>,
}

impl AbEngine {
    /// A new engine with the default limits, not searching.
    pub fn new() -> AbEngine {
        AbEngine {
            limits: SearchLimits::default(),
            // up from the start: a new engine can search without the caller touching the flag
            run_flag: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl Default for AbEngine {
    /// The same engine as `AbEngine::new()`.
    fn default() -> Self {
        Self::new()
    }
}

impl Engine for AbEngine {
    /// `AB`.
    fn name(&self) -> &str {
        "AB"
    }

    /// A handle to the engine's run flag: lowering it stops the search that runs.
    fn run_flag(&self) -> Arc<AtomicBool> {
        // another handle to the same bool, not a copy
        Arc::clone(&self.run_flag)
    }

    /// Keeps `limits` for the searches that get none of their own.
    fn set_limits(&mut self, limits: SearchLimits) {
        self.limits = limits;
    }

    /// The `n` best moves of `pos`, best first (`search`). The fast way: the search keeps no
    /// lines and reports nothing. Same moves, in the same order, as `get_moves_with_info` when
    /// both finish the same depth.
    fn get_moves(&mut self, pos: &Position, n: usize, limits: Option<SearchLimits>) -> Vec<Move> {
        self.search::<NoLine>(pos, n, limits, &mut |_| {})
    }

    /// The `n` best moves of `pos`, best first, like `get_moves`, with the search keeping its
    /// lines and reporting to `report` (`search`): once per finished depth.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        self.search::<Line>(pos, n, limits, report)
    }

    /// The material balance of `pos`, from the side to move's point of view.
    fn get_eval(&mut self, pos: &Position) -> i32 {
        Self::evaluate(pos)
    }
}
