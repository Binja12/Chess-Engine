//! The search the engine plays with: alpha-beta, one depth after another, until the depth is
//! done, the time is over or the run flag is lowered.

use std::sync::atomic::Ordering;
use std::time::Instant;

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::Position;
use engine_api::{Score, SearchInfo, SearchLimits};

use crate::control::SearchControl;
use crate::line::{LineKeeper, MAX_DEPTH};
use crate::{AbEngine, INFINITY, MATE};

impl AbEngine {
    /// The score of `pos` searched `depth` half-moves deep, like `minmax`, without searching moves
    /// that cannot change the answer. `alpha` is the score the side to move is already sure of
    /// from an earlier choice, `beta` the score the opponent is already sure of, both from the side
    /// to move's point of view.
    /// The score is exact when it is between `alpha` and `beta`. At `alpha` or below, the true
    /// score is at most the one returned; at `beta` or above, it is at least the one returned.
    /// `line`, `ply` and `L` are as in `minmax`; the line is the best line only when the score is
    /// exact. `control` counts every position searched and can stop the search: once
    /// `control.is_stopped()` is `true`, the score and the line mean nothing and the caller has to
    /// return too.
    fn alphabeta<L: LineKeeper>(
        pos: &mut Position,
        depth: u32,
        ply: u32,
        mut alpha: i32,
        beta: i32,
        line: &mut L,
        control: &mut SearchControl,
    ) -> i32 {
        // this node's best line so far: none yet
        line.clear();
        // told to stop, or no position left in the node limit: the score no longer matters
        if control.should_stop_at_position() {
            return 0;
        }
        // one more position looked at
        control.count_position();

        // no legal moves: the game is over, whatever depth is left
        let moves = legal_moves(pos);
        if moves.is_empty() {
            return if pos.in_check() {
                // checkmate: lost for the side to move, less bad the further from the root
                -(MATE - ply as i32)
            } else {
                0 // stalemate: a draw
            };
        }
        if depth == 0 {
            return Self::evaluate(pos);
        }

        let mut best = -INFINITY;
        // where each child writes its best line; on the stack, reused for every child
        let mut child_line = L::new();
        for &mv in moves.as_slice() {
            let undo = pos.make_move(mv);
            // the child sees the two bounds from the other side: swapped and negated, like its
            // score
            let score = -Self::alphabeta(
                pos,
                depth - 1,
                ply + 1,
                -beta,
                -alpha,
                &mut child_line,
                control,
            );
            pos.unmake_move(mv, undo);
            // stopped somewhere below: this score means nothing, and the moves left are not
            // searched
            if control.is_stopped() {
                return 0;
            }
            if score > best {
                best = score;
                // the new best line: this move, then the child's best line
                line.set(mv, &child_line);
                // the side to move is now sure of this score
                alpha = alpha.max(score);
                // at least as good as what the opponent is sure of elsewhere: the opponent
                // never lets the game come here, so the other moves do not matter
                if score >= beta {
                    break;
                }
            }
        }
        best
    }

    /// The root of the search: the legal moves of `pos` searched `depth` half-moves deep (the root
    /// move counts as one) with alpha-beta, the best `n` kept. Each entry is a score and its line,
    /// the line starting with the root move; best first, at most `n` entries, none when `pos` has
    /// no legal move. The scores of the entries are exact, the same as `minmax` gives. Between
    /// moves of the same score, the one that comes first in the move list is kept.
    /// With `NoLine` as `L` no lines are kept: each entry's line is its root move alone.
    /// `control` counts every position searched below the root. `None` when `control` stopped the
    /// search before every root move was searched: a depth that is not finished has no answer.
    fn search_root<L: LineKeeper>(
        pos: &mut Position,
        n: usize,
        depth: u32,
        control: &mut SearchControl,
    ) -> Option<Vec<(i32, Vec<Move>)>> {
        // the entries kept so far, best first, never more than n
        let mut scored: Vec<(i32, Vec<Move>)> = Vec::new();
        if n == 0 {
            return Some(scored);
        }
        // the root move is the first half-move, so its child is searched one less; depth 0 is
        // searched as depth 1, so there is always a move to answer with
        let child_depth = depth.max(1) - 1;

        let moves = legal_moves(pos);
        let mut child_line = L::new();
        for &mv in moves.as_slice() {
            // a move is only worth keeping if it beats the worst of the n kept; until n are
            // kept, every move is
            let alpha = if scored.len() == n {
                scored[n - 1].0
            } else {
                -INFINITY
            };
            let undo = pos.make_move(mv);
            // the child's score is from the opponent's view: negate it to get the root side's.
            // The root's children are one half-move from the root: ply 1. Nothing bounds the
            // root's score from above, so a score above alpha is exact
            let score = -Self::alphabeta(
                pos,
                child_depth,
                1,
                -INFINITY,
                -alpha,
                &mut child_line,
                control,
            );
            pos.unmake_move(mv, undo);
            // stopped before this move was searched to the end: this depth has no answer
            if control.is_stopped() {
                return None;
            }
            // not better than the worst kept move: it is not among the n best
            if score <= alpha {
                continue;
            }
            // the root move's line: the move, then the child's best line. A Vec here is fine:
            // one per root move, not one per node
            let mut root_line = vec![mv];
            root_line.extend_from_slice(child_line.as_slice());
            // keep the entries best first: after every entry that scores at least as much
            let at = scored.partition_point(|(kept, _line)| *kept >= score);
            scored.insert(at, (score, root_line));
            scored.truncate(n);
        }
        Some(scored)
    }

    /// One whole search of `pos` for its `n` best moves, best first: depth 1, then 2, then 3 and
    /// so on (`search_root` each time), until something ends it:
    /// - the depth in the limits is done (at most `MAX_DEPTH`, what a `Line` can hold; a depth of
    ///   0 counts as 1);
    /// - the time in the limits is over;
    /// - the positions in the limits are used up (the node limit);
    /// - the run flag is lowered.
    ///
    /// The limits are `limits`, or the ones from `set_limits` when `limits` is `None`. The run
    /// flag is raised first, so the search runs whatever the flag was before.
    ///
    /// The answer is the one of the last depth that was finished: a depth that was cut off has
    /// none. When not even depth 1 was finished, it is the first `n` legal moves as the board
    /// gives them. `report` gets one report per finished depth (the depth, the best move's
    /// score, the positions searched so far, the best line); when no depth was finished, one
    /// report with depth 0, the position's own evaluation and the first move. No moves and no
    /// report when `pos` has no legal move or `n` is 0.
    pub(crate) fn search<L: LineKeeper>(
        &self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        let started = Instant::now();
        // a search starts: it may run until someone lowers the flag
        self.run_flag.store(true, Ordering::Relaxed);
        let limits = limits.unwrap_or(self.limits);
        let last_depth = limits
            .depth
            .unwrap_or(MAX_DEPTH as u32)
            .clamp(1, MAX_DEPTH as u32);
        let deadline = limits.time.map(|time| started + time);
        let mut control = SearchControl::new(&self.run_flag, deadline, limits.nodes);

        // the search plays moves on the position, so it gets a copy
        let mut p = pos.clone();
        // the answer until a depth is finished: the first n legal moves
        let mut answer: Vec<Move> = legal_moves(&mut p)
            .as_slice()
            .iter()
            .take(n)
            .copied()
            .collect();
        if answer.is_empty() {
            return answer;
        }

        let mut finished_depths = 0;
        for depth in 1..=last_depth {
            // no time or nodes left, or told to stop: do not start another depth
            if control.should_stop_between_depths() {
                break;
            }
            // cut off inside this depth: the answer of the depth before stands
            let Some(lines) = Self::search_root::<L>(&mut p, n, depth, &mut control) else {
                break;
            };
            // each line starts with its root move: that is the move to answer with
            answer = lines.iter().map(|(_score, line)| line[0]).collect();
            finished_depths = depth;
            // the first entry is the best move with its line
            let (score, line) = &lines[0];
            report(&SearchInfo {
                depth,
                score: Self::report_score(*score),
                nodes: control.nodes(),
                pv: line.clone(),
            });
        }
        // nothing was searched to the end: still say what the answer is
        if finished_depths == 0 {
            report(&SearchInfo {
                depth: 0,
                score: Score::Centipawns(Self::evaluate(pos)),
                nodes: control.nodes(),
                pv: vec![answer[0]],
            });
        }
        answer
    }

    /// A score of the search as a report gives it: a mate as its number of moves (positive when
    /// the side to move mates, negative when it gets mated), anything else in centipawns.
    fn report_score(score: i32) -> Score {
        // how many half-moves until the mate, if `score` is a mate score
        let mate_plies = MATE - score.abs();
        if mate_plies <= MAX_DEPTH as i32 {
            // half-moves to moves, rounded up: the mating side makes the last one
            let moves = (mate_plies + 1) / 2;
            Score::Mate(if score > 0 { moves } else { -moves })
        } else {
            Score::Centipawns(score)
        }
    }
}
