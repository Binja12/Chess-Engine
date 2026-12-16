//! The evaluation: how good a position is without searching, by material alone.

use board::color::Color;
use board::piece::PieceKind;
use board::position::Position;

use crate::AbEngine;

impl AbEngine {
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
}
