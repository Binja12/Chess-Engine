//! # Material evaluation (CE-12)
//!
//! **What is tested.** `AbEngine::get_eval` through the `Engine` trait: centipawns from the side
//! to move's point of view (the trait's contract: +100 means the side to move is about a pawn
//! better).
//! - the start position is 0: both sides have the same material;
//! - one extra piece is worth something, and more the stronger the piece: pawn < knight and
//!   bishop < rook < queen;
//! - a pawn is worth about 100 (between 50 and 150): the unit is the centipawn;
//! - the point of view is the side to move's: the same position with the other side to move has
//!   the opposite sign;
//! - the colors do not matter: a position and its mirror (ranks flipped, colors swapped, the other
//!   side to move) get the same evaluation.
//!
//! Every position here is quiet: nothing can be captured and no king is in check. So the tests
//! hold whether `get_eval` only counts material or searches first.
//!
//! Run only these tests with `cargo test -p engine-ab --test eval_tests`.

use board::position::{Position, START_FEN};
use engine_ab::AbEngine;
use engine_api::Engine;

/// White is a pawn up, White to move.
const PAWN_UP: &str = "6k1/8/8/8/8/8/P7/6K1 w - - 0 1";
/// White is a knight up, White to move.
const KNIGHT_UP: &str = "6k1/8/8/8/8/8/8/1N4K1 w - - 0 1";
/// White is a bishop up, White to move.
const BISHOP_UP: &str = "6k1/8/8/8/8/8/1B6/6K1 w - - 0 1";
/// White is a rook up, White to move.
const ROOK_UP: &str = "6k1/8/8/8/8/8/8/R5K1 w - - 0 1";
/// White is a queen up, White to move.
const QUEEN_UP: &str = "6k1/8/8/8/8/8/8/Q5K1 w - - 0 1";

/// White's queen against Black's rook, nothing attacked: White is better by a queen minus a rook.
const QUEEN_AGAINST_ROOK: &str = "6k1/7r/8/8/Q7/8/8/6K1 w - - 0 1";

/// Parses a FEN that the test knows is valid.
fn parse(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|e| panic!("{fen:?} should parse, got {e:?}"))
}

/// The same FEN with Black to move instead of White.
fn black_to_move(fen: &str) -> String {
    fen.replacen(" w ", " b ", 1)
}

/// The mirror of a FEN: ranks flipped (rank 1 becomes rank 8), colors swapped, the other side to
/// move, castling rights and the en passant square swapped with them. It is the same position
/// seen from the other side, so it should get the same evaluation.
fn mirror(fen: &str) -> String {
    let fields: Vec<&str> = fen.split(' ').collect();
    let swap_case = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else {
                    c.to_ascii_uppercase()
                }
            })
            .collect()
    };
    let board: Vec<String> = fields[0].split('/').rev().map(swap_case).collect();
    let side = if fields[1] == "w" { "b" } else { "w" };
    // castling rights keep the FEN order: white's (uppercase) first
    let castling = if fields[2] == "-" {
        "-".to_string()
    } else {
        let swapped = swap_case(fields[2]);
        let mut rights: Vec<char> = swapped.chars().collect();
        rights.sort_by_key(|c| "KQkq".find(*c));
        rights.into_iter().collect()
    };
    // an en passant square moves from rank 3 to rank 6 and back
    let en_passant = match fields[3] {
        "-" => "-".to_string(),
        ep => {
            let file = &ep[..1];
            let rank = if &ep[1..] == "3" { "6" } else { "3" };
            format!("{file}{rank}")
        }
    };
    format!(
        "{} {} {} {} {} {}",
        board.join("/"),
        side,
        castling,
        en_passant,
        fields[4],
        fields[5]
    )
}

/// The engine's evaluation of the position in `fen`.
fn eval(fen: &str) -> i32 {
    AbEngine::new().get_eval(&parse(fen))
}

// 1. the start position is 0: both sides have the same material
#[test]
fn start_position_is_zero() {
    assert_eq!(eval(START_FEN), 0);
}

// 2. one extra piece is worth something, and more the stronger the piece (the knight and the
//    bishop may be worth the same)
#[test]
fn stronger_pieces_are_worth_more() {
    let pawn = eval(PAWN_UP);
    let knight = eval(KNIGHT_UP);
    let bishop = eval(BISHOP_UP);
    let rook = eval(ROOK_UP);
    let queen = eval(QUEEN_UP);
    assert!(pawn > 0, "a pawn up: {pawn}");
    assert!(
        knight > pawn && bishop > pawn,
        "pawn {pawn}, knight {knight}, bishop {bishop}"
    );
    assert!(
        rook > knight && rook > bishop,
        "knight {knight}, bishop {bishop}, rook {rook}"
    );
    assert!(queen > rook, "rook {rook}, queen {queen}");
}

// 3. the unit is the centipawn: a pawn is worth about 100
#[test]
fn a_pawn_is_about_100() {
    let pawn = eval(PAWN_UP);
    assert!((50..=150).contains(&pawn), "a pawn up: {pawn}");
}

// 4. the point of view is the side to move's: White a piece up is good for White to move and bad
//    for Black to move, by the same amount
#[test]
fn the_side_to_move_sees_the_opposite_sign() {
    for fen in [
        PAWN_UP,
        KNIGHT_UP,
        BISHOP_UP,
        ROOK_UP,
        QUEEN_UP,
        QUEEN_AGAINST_ROOK,
    ] {
        let white = eval(fen);
        let black = eval(&black_to_move(fen));
        assert!(white > 0, "{fen}, White to move: {white}");
        assert_eq!(black, -white, "{fen}: White to move {white}");
    }
}

// 5. the colors do not matter: a position and its mirror get the same evaluation (the side to move
//    has the same material in both)
#[test]
fn a_mirrored_position_gets_the_same_evaluation() {
    // the test's own check that mirror works: the start position is its own mirror, apart from
    // the side to move
    assert_eq!(
        mirror(START_FEN),
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b KQkq - 0 1"
    );
    for fen in [PAWN_UP, ROOK_UP, QUEEN_UP, QUEEN_AGAINST_ROOK] {
        let original = eval(fen);
        let mirrored = mirror(fen);
        assert_eq!(eval(&mirrored), original, "{fen} and its mirror {mirrored}");
    }
}
