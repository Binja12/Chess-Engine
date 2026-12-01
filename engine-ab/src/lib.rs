use board::color::Color;
use board::movegen::legal_moves;
use board::piece::PieceKind;
use engine_api::{DEFAULT_TIME, Engine, SearchLimits};

// the Line struct: a line of moves kept on the stack, in line.rs
mod line;
use line::{Line, MAX_DEPTH};

/// The depth searched when the limits give none (the default limits give only a time).
/// Your choice: change it as you like.
const DEFAULT_DEPTH: u32 = 3;

/// The score of a checkmate, far above any material score: being mated is -MATE.
const MATE: i32 = 1_000_000;

/// Worse than any real score, the starting point when looking for a maximum. It is not i32::MIN,
/// because -i32::MIN does not fit in an i32.
const INFINITY: i32 = 2_000_000;

pub struct AbEngine {
    pub limits: SearchLimits,
}

impl AbEngine {
    pub fn new() -> AbEngine {
        AbEngine {
            limits: SearchLimits::default(),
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
    pub fn evaluate(pos: &board::position::Position) -> i32 {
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
    fn minmax(pos: &mut board::position::Position, depth: u32, ply: u32, line: &mut Line) -> i32 {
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
        let mut child_line = Line::new();
        for &mv in moves.as_slice() {
            let undo = pos.make_move(mv);
            // the child's score is from the opponent's view: negate it to get ours
            let score = -Self::minmax(pos, depth - 1, ply + 1, &mut child_line);
            pos.unmake_move(mv, undo);
            if score > best {
                best = score;
                // the new best line: this move, then the child's best line
                line.set(mv, &child_line);
            }
        }
        best
    }

    /// The root of the search: every legal move of `pos` searched `depth` half-moves deep (the root
    /// move counts as one), the best `n` kept. Each entry is a score and its line, the line starting
    /// with the root move; best first, at most `n` entries, none when `pos` has no legal move.
    fn search_root(
        pos: &mut board::position::Position,
        n: usize,
        depth: u32,
    ) -> Vec<(i32, Vec<board::moves::Move>)> {
        // the root move is the first half-move, so its child is searched one less; depth 0 is
        // searched as depth 1, so there is always a move to answer with
        let child_depth = depth.max(1) - 1;

        let moves = legal_moves(pos);
        let mut scored: Vec<(i32, Vec<board::moves::Move>)> = Vec::new();
        let mut child_line = Line::new();
        for &mv in moves.as_slice() {
            let undo = pos.make_move(mv);
            // the child's score is from the opponent's view: negate it to get the root side's
            // the root's children are one half-move from the root: ply 1
            let score = -Self::minmax(pos, child_depth, 1, &mut child_line);
            pos.unmake_move(mv, undo);
            // the root move's line: the move, then the child's best line. A Vec here is fine:
            // one per root move, not one per node
            let mut root_line = vec![mv];
            root_line.extend_from_slice(child_line.as_slice());
            scored.push((score, root_line));
        }

        // best first: highest score first
        scored.sort_by_key(|(score, _line)| -score);
        scored.truncate(n);
        scored
    }
}

impl Default for AbEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine for AbEngine {
    fn set_limits(&mut self, limits: engine_api::SearchLimits) {
        self.limits = limits;
    }

    fn get_moves(
        &mut self,
        pos: &board::position::Position,
        n: usize,
        limits: Option<engine_api::SearchLimits>,
    ) -> Vec<board::moves::Move> {
        // the limits for this search: the ones passed in, or else the ones from set_limits
        let limits = limits.unwrap_or(self.limits);
        // never deeper than a Line can hold
        let depth = limits.depth.unwrap_or(DEFAULT_DEPTH).min(MAX_DEPTH as u32);
        // search_root plays moves on the position, so it gets a copy
        let mut p = pos.clone();
        // each line starts with its root move: that is the move to return
        Self::search_root(&mut p, n, depth)
            .into_iter()
            .map(|(_score, line)| line[0])
            .collect()
    }

    fn get_eval(&mut self, pos: &board::position::Position) -> i32 {
        Self::evaluate(pos)
    }
}
