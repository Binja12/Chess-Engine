//! `RandomEngine`: plays random legal moves, every legal move with the same chance. It knows the
//! rules and nothing else, which makes it the simplest engine that can play whole games: it
//! tests the pipeline (engine trait, UCI binary, Lichess) before any search exists.

// the seeded random number generator and the random pick, in rng.rs
mod rng;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use board::position::Position;
use board::{movegen::legal_moves, moves::Move};
use engine_api::{Engine, Score, SearchInfo, SearchLimits};
use rng::Rng;

/// An engine that picks uniformly random legal moves, drawn from its own seeded random number
/// generator: the same seed always gives the same moves, so a game can be replayed exactly.
pub struct RandomEngine {
    /// Where the random picks come from.
    rng: Rng,
    /// The limits from `set_limits`, the default ones until it is called.
    limits: SearchLimits,
    run_flag: Arc<AtomicBool>,
}

impl RandomEngine {
    /// A new engine with the default limits, its random numbers starting from `seed`. Every seed
    /// works, 0 too.
    pub fn new(seed: u64) -> RandomEngine {
        RandomEngine {
            rng: Rng::new(seed),
            limits: SearchLimits::default(),
            // not searching until the caller raises it
            run_flag: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Engine for RandomEngine {
    /// `Random`.
    fn name(&self) -> &str {
        "Random"
    }

    /// A handle to the engine's run flag. Picking a move takes no time, so the engine never has
    /// to look at it.
    fn run_flag(&self) -> Arc<AtomicBool> {
        // another handle to the same bool, not a copy
        Arc::clone(&self.run_flag)
    }

    /// Keeps `limits` for the searches that get none of their own.
    fn set_limits(&mut self, limits: SearchLimits) {
        self.limits = limits;
    }

    /// `n` different legal moves of `pos`, picked at random: every legal move has the same chance
    /// to be picked, and to come first. All of them, in random order, when `pos` has at most `n`;
    /// none when it has none. The limits do not matter: picking takes no time.
    ///
    /// Reports once: depth 1 (it looks one move ahead), score 0 (it has no idea who is better),
    /// the legal moves as nodes, and the move it plays first as the line. Nothing when it plays
    /// nothing.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        // the limits this search would use: the ones passed in, or else the kept ones
        let _limits = limits.unwrap_or(self.limits);
        // `legal_moves` plays each move to test it, so it needs a copy it may change
        let moves = legal_moves(&mut pos.clone()).as_slice().to_vec();
        let looked_at = moves.len() as u64;
        let picked = self.rng.pick(moves, n);
        if let Some(&best) = picked.first() {
            report(&SearchInfo {
                depth: 1,
                score: Score::Centipawns(0),
                nodes: looked_at,
                pv: vec![best],
            });
        }
        picked
    }

    /// Always 0: the random engine has no idea who is better.
    fn get_eval(&mut self, _pos: &Position) -> i32 {
        0
    }
}
