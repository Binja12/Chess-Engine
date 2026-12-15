use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use board::color::Color;
use board::movegen::legal_moves;
use board::moves::Move;
use board::piece::PieceKind;
use board::position::Position;
use engine_api::{Engine, Score, SearchInfo, SearchLimits};

// where the search keeps its best line (Line) or keeps none (NoLine), in line.rs
// public so the tests can call `minmax`, which names a `LineKeeper`
pub mod line;
use line::{Line, LineKeeper, MAX_DEPTH, NoLine};

/// The depth searched when the limits give none (the default limits give only a time).
/// Your choice: change it as you like.
const DEFAULT_DEPTH: u32 = 3;

/// The score of a checkmate, far above any material score: being mated is -MATE.
const MATE: i32 = 1_000_000;

/// Worse than any real score, the starting point when looking for a maximum. It is not i32::MIN,
/// because -i32::MIN does not fit in an i32.
const INFINITY: i32 = 2_000_000;

/// Engine A: picks its moves by searching the game tree and scoring positions by material.
pub struct AbEngine {
    /// The limits from `set_limits`, the default ones until it is called.
    pub limits: SearchLimits,
    /// `true` while the caller wants the search to go on; the caller writes it, the engine reads it.
    run_flag: Arc<AtomicBool>,
}

impl AbEngine {
    /// A new engine with the default limits, not searching.
    pub fn new() -> AbEngine {
        AbEngine {
            limits: SearchLimits::default(),
            // not searching until the caller raises it
            run_flag: Arc::new(AtomicBool::new(false)),
        }
    }
    /// The material value of one piece, in centipawns. The king is never captured, so it counts 0.
    fn piece_value(kind: PieceKind) -> i32 {
        match kind {
            PieceKind::Pawn => 100,
            PieceKind::Knight => 300,
            PieceKind::Bishop => 300,
            PieceKind::Rook => 500,
            PieceKind::Queen => 900,
            PieceKind::King => 0,
        }
    }

    /// Material balance in centipawns, from the side to move's point of view.
    pub fn evaluate(pos: &Position) -> i32 {
        let kinds = [
            PieceKind::Pawn,
            PieceKind::Knight,
            PieceKind::Bishop,
            PieceKind::Rook,
            PieceKind::Queen,
        ];
        // White's material minus Black's
        let mut valuation = 0;
        for kind in kinds {
            let white = pos.pieces(Color::White, kind).count() as i32;
            let black = pos.pieces(Color::Black, kind).count() as i32;
            valuation += Self::piece_value(kind) * (white - black);
        }
        // flip the sign when Black is to move
        if pos.side_to_move() == Color::White {
            valuation
        } else {
            -valuation
        }
    }

    /// The score of `pos` searched `depth` half-moves deep, from the side to move's point of view.
    /// `line` is filled with the best line from `pos` downward (empty at a leaf or a game end).
    /// `ply` is how many half-moves `pos` is from the root (the root's children are ply 1).
    /// `L` decides whether lines are kept (`Line`) or not (`NoLine`): the scores are the same.
    /// `nodes` goes up by one for every position searched.
    /// Public as the fixed reference of the equivalence tests (CE-13).
    pub fn minmax<L: LineKeeper>(
        pos: &mut Position,
        depth: u32,
        ply: u32,
        line: &mut L,
        nodes: &mut u64,
    ) -> i32 {
        // one more position looked at
        *nodes += 1;
        // this node's best line so far: none yet
        line.clear();

        // no legal moves: the game is over, whatever depth is left
        let moves = legal_moves(pos);
        if moves.is_empty() {
            return if pos.in_check() {
                // checkmate: lost for the side to move. The further from the root, the less bad,
                // so a faster mate scores higher for the winner and a slower one for the loser
                -(MATE - ply as i32)
            } else {
                0 // stalemate: a draw
            };
        }
        if depth == 0 {
            return Self::evaluate(pos);
        }

        // every side picks the move that is best for itself: the maximum, from its own view
        let mut best = -INFINITY;
        // where each child writes its best line; on the stack, reused for every child
        let mut child_line = L::new();
        for &mv in moves.as_slice() {
            let undo = pos.make_move(mv);
            // the child's score is from the opponent's view: negate it to get ours
            let score = -Self::minmax(pos, depth - 1, ply + 1, &mut child_line, nodes);
            pos.unmake_move(mv, undo);
            if score > best {
                best = score;
                // the new best line: this move, then the child's best line
                line.set(mv, &child_line);
            }
        }
        best
    }

    /// The score of `pos` searched `depth` half-moves deep, like `minmax`, without searching moves
    /// that cannot change the answer. `alpha` is the score the side to move is already sure of
    /// from an earlier choice, `beta` the score the opponent is already sure of, both from the side
    /// to move's point of view.
    /// The score is exact when it is between `alpha` and `beta`. At `alpha` or below, the true
    /// score is at most the one returned; at `beta` or above, it is at least the one returned.
    /// `line`, `ply`, `L` and `nodes` are as in `minmax`; the line is the best line only when the
    /// score is exact.
    fn alphabeta<L: LineKeeper>(
        pos: &mut Position,
        depth: u32,
        ply: u32,
        mut alpha: i32,
        beta: i32,
        line: &mut L,
        nodes: &mut u64,
    ) -> i32 {
        // one more position looked at
        *nodes += 1;
        // this node's best line so far: none yet
        line.clear();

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
                nodes,
            );
            pos.unmake_move(mv, undo);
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
    /// `nodes` goes up by one for every position searched below the root.
    fn search_root<L: LineKeeper>(
        pos: &mut Position,
        n: usize,
        depth: u32,
        nodes: &mut u64,
    ) -> Vec<(i32, Vec<Move>)> {
        // the entries kept so far, best first, never more than n
        let mut scored: Vec<(i32, Vec<Move>)> = Vec::new();
        if n == 0 {
            return scored;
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
                nodes,
            );
            pos.unmake_move(mv, undo);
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
        scored
    }

    /// How deep a search with `limits` goes, in half-moves: the depth in `limits`, or in the limits
    /// from `set_limits` when `limits` is `None`, or `DEFAULT_DEPTH` when they name none. At least
    /// 1, so there is always a move, and at most `MAX_DEPTH`, what a `Line` can hold.
    fn search_depth(&self, limits: Option<SearchLimits>) -> u32 {
        let limits = limits.unwrap_or(self.limits);
        limits
            .depth
            .unwrap_or(DEFAULT_DEPTH)
            .clamp(1, MAX_DEPTH as u32)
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

impl Default for AbEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine for AbEngine {
    /// `AB`.
    fn name(&self) -> &str {
        "AB"
    }

    /// A handle to the engine's run flag.
    fn run_flag(&self) -> Arc<AtomicBool> {
        // another handle to the same bool, not a copy
        Arc::clone(&self.run_flag)
    }

    /// Keeps `limits` for the searches that get none of their own.
    fn set_limits(&mut self, limits: SearchLimits) {
        self.limits = limits;
    }

    /// The `n` best moves of `pos`, best first, searched to the depth in the limits. The fast way:
    /// the search keeps no lines and reports nothing. Same moves, in the same order, as
    /// `get_moves_with_info`.
    fn get_moves(&mut self, pos: &Position, n: usize, limits: Option<SearchLimits>) -> Vec<Move> {
        let depth = self.search_depth(limits);
        // search_root plays moves on the position, so it gets a copy
        let mut p = pos.clone();
        let mut nodes = 0;
        // without lines, each entry's line is its root move alone: that is the move to return
        Self::search_root::<NoLine>(&mut p, n, depth, &mut nodes)
            .into_iter()
            .map(|(_score, line)| line[0])
            .collect()
    }

    /// The `n` best moves of `pos`, best first, like `get_moves`, with the search keeping its
    /// lines. Reports once, when the search is done: the depth searched, the best move's score,
    /// the positions searched and the best line. Nothing when it answers with no move.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        let depth = self.search_depth(limits);
        // search_root plays moves on the position, so it gets a copy
        let mut p = pos.clone();
        let mut nodes = 0;
        let lines = Self::search_root::<Line>(&mut p, n, depth, &mut nodes);
        // the first entry is the best move with its line
        if let Some((score, line)) = lines.first() {
            report(&SearchInfo {
                depth,
                score: Self::report_score(*score),
                nodes,
                pv: line.clone(),
            });
        }
        // each line starts with its root move: that is the move to return
        lines.into_iter().map(|(_score, line)| line[0]).collect()
    }

    /// The material balance of `pos`, from the side to move's point of view.
    fn get_eval(&mut self, pos: &Position) -> i32 {
        Self::evaluate(pos)
    }
}
