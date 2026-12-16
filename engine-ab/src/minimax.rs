//! Plain minimax: every move of every position, nothing skipped. The engine does not play with
//! it; it is the fixed reference the equivalence tests compare the real search to (CE-13).

use board::movegen::legal_moves;
use board::position::Position;

use crate::line::LineKeeper;
use crate::{AbEngine, INFINITY, MATE};

impl AbEngine {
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
}
