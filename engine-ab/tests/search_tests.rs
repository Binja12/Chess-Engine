//! # Alpha-beta search (CE-12)
//!
//! **What is tested.** `AbEngine::get_moves` through the `Engine` trait, at fixed depths: the
//! limits name a depth and nothing else, so no time limit cuts a search short.
//! - it answers by the rules: no moves at checkmate or stalemate, still a legal move when the
//!   game is drawn by a rule, `n` different legal moves, every legal move once when `n` is large;
//! - the depth decides what it sees: at depth 1 its queen takes a pawn defended by a pawn, at
//!   depth 2 it sees the recapture and does not. The depth works set with `set_limits` and passed
//!   to `get_moves`; the one passed is for that search only;
//! - it takes free material: a hanging queen;
//! - checkmate beats any material: it mates in one rather than win a queen, at depth 1, 2 and 3
//!   (the CE-12 "done when" asks for depth 3);
//! - it does not win a bishop when that lets the opponent mate in one (depth 2 and 3);
//! - it finds a mate in two (depth 3 and 4);
//! - it takes the fastest mate: with a mate in one on the board, deeper searches still play it;
//! - `n` moves come best first: three captures worth a queen, a rook and a knight come in that
//!   order, at depth 1 and 2;
//! - it keeps no game: asked about positions one after another, it gives the same answers as a
//!   new engine asked about each one alone;
//! - with the default limits (1 second, no depth) it still answers with a legal move. What it
//!   does without a depth is up to the engine; a UCI engine must answer every `go`.
//!
//! Where a test expects a mate, it checks the mate itself with the board crate's rules (CE-257),
//! so a failure points at the engine, not at the position.
//!
//! Run only these tests with `cargo test -p engine-ab --test search_tests`.

use std::collections::HashSet;

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_ab::AbEngine;
use engine_api::{Engine, SearchLimits};

/// Kiwipete (perft position 2): a busy middlegame position, 48 legal moves.
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// Fool's mate: after 1. f3 e5 2. g4 Qh4# White is checkmated.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// Stalemate: Black's king is not in check, but the f7 queen and the g6 king cover every square
/// next to it.
const STALEMATE: &str = "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1";

/// Black has a single legal move, h8h7: the g1 rook covers the whole g-file.
const ONE_LEGAL_MOVE: &str = "7k/8/5K2/8/8/8/8/6R1 b - - 0 1";

/// 100 half-moves without a capture or a pawn move: drawn by the 50-move rule, though White has
/// 17 legal moves.
const FIFTY_MOVES: &str = "8/8/2k5/8/8/8/4R3/4K3 w - - 100 90";

/// King and bishop against king: drawn by insufficient material, though White has 13 legal
/// moves.
const KING_AND_BISHOP: &str = "8/8/2k5/8/8/8/4B3/4K3 w - - 0 1";

/// The knights go out and come back: after these 4 moves the position is the same as before.
const KNIGHT_DANCE: [&str; 4] = ["g1f3", "g8f6", "f3g1", "f6g8"];

/// Black's queen on d5 hangs: the d1 rook takes it for free (d1d5).
const HANGING_QUEEN: &str = "6k1/8/8/3q4/8/8/8/3R2K1 w - - 0 1";

/// White's queen can take the d5 pawn (d1d5), but the e6 pawn takes the queen back: a pawn won at
/// depth 1, a queen for a pawn lost at depth 2.
const POISONED_PAWN: &str = "6k1/8/4p3/3p4/8/8/8/3Q2K1 w - - 0 1";

/// White mates in one with Re8# (e1e8: the f7, g7 and h7 pawns block Black's king), or wins the
/// a5 queen with Nxa5 (b3a5).
const MATE_OR_QUEEN: &str = "6k1/5ppp/8/q7/8/1N6/6PP/4R2K w - - 0 1";

/// White's knight can take the b7 bishop (c5b7), but then Black mates with Ra1#: White's king is
/// shut in by its own f2, g2 and h2 pawns, and nothing can block the first rank.
const BISHOP_BAIT: &str = "r5k1/1b3ppp/8/2N5/8/8/5PPP/6K1 w - - 0 1";

/// White mates in two with two rooks, and not in one: 1. Rb7 (or Ra7) Kg8 2. Ra8# (or Rb8#).
const MATE_IN_TWO: &str = "7k/8/8/8/8/8/1R6/R5K1 w - - 0 1";

/// White mates in one with Rb8# (the a7 rook covers the seventh rank), and has slower mates too.
const FAST_MATE: &str = "7k/R7/8/8/8/8/8/1R4K1 w - - 0 1";

/// Three Black pieces hang, nothing defends them, and Black can take nothing back: the queen
/// (b3a5), the rook (f4d6) and the knight (h1h4).
const THREE_CAPTURES: &str = "6k1/8/3r4/q7/5B1n/1N6/8/6KR w - - 0 1";

/// The same three free captures, and a trap: the queen can take the f7 rook with check (c4f7),
/// but the king takes the queen back: searched to depth 2 it is the worst capture.
const THREE_CAPTURES_AND_A_TRAP: &str = "6k1/5r2/3r1p2/q7/2Q2B1n/1N6/8/6KR w - - 0 1";

/// Parses a FEN that the test knows is valid.
fn parse(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|e| panic!("{fen:?} should parse, got {e:?}"))
}

/// The legal moves of `pos`, from the board crate (checked by perft and the oracle in CE-8).
fn legal(pos: &Position) -> Vec<Move> {
    legal_moves(&mut pos.clone()).as_slice().to_vec()
}

/// The moves as UCI text (e.g. `e2e4`), for comparing and for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// The legal move of `pos` with this UCI text.
fn find(pos: &Position, text: &str) -> Move {
    legal(pos)
        .into_iter()
        .find(|mv| mv.to_string() == text)
        .unwrap_or_else(|| panic!("{text} is not a legal move in {}", pos.to_fen()))
}

/// The position reached by playing the moves with these UCI texts from the start position. Like
/// a game's position, it carries their history.
fn play(moves: &[&str]) -> Position {
    let mut pos = parse(START_FEN);
    for text in moves {
        let mv = find(&pos, text);
        pos.make_move(mv);
    }
    pos
}

/// Limits that search to `depth` half-moves and nothing else: no node or time limit.
fn depth(depth: u32) -> SearchLimits {
    SearchLimits {
        depth: Some(depth),
        nodes: None,
        time: None,
    }
}

/// The engine's best move in `pos` searched to `d`, as UCI text. Panics unless it is exactly one
/// legal move.
fn best(engine: &mut AbEngine, pos: &Position, d: u32) -> String {
    let answer = engine.get_moves(pos, 1, Some(depth(d)));
    assert!(
        answer.len() == 1 && legal(pos).contains(&answer[0]),
        "depth {d}: {:?} is not one legal move of {}",
        texts(&answer),
        pos.to_fen()
    );
    answer[0].to_string()
}

/// Whether playing `mv` in `pos` checkmates the other side.
fn mates(pos: &Position, mv: Move) -> bool {
    let mut after = pos.clone();
    after.make_move(mv);
    after.is_checkmate()
}

/// Whether the side to move in `pos` has a mate in one.
fn has_mate_in_one(pos: &Position) -> bool {
    legal(pos).into_iter().any(|mv| mates(pos, mv))
}

/// Whether playing `mv` in `pos` forces mate on the next move: the opponent has at least one
/// reply (it is not checkmate or stalemate), and after every reply there is a mate in one.
fn forces_mate_next_move(pos: &Position, mv: Move) -> bool {
    let mut after = pos.clone();
    after.make_move(mv);
    let replies = legal(&after);
    !replies.is_empty()
        && replies.into_iter().all(|reply| {
            let mut next = after.clone();
            next.make_move(reply);
            has_mate_in_one(&next)
        })
}

// 1. no moves when the side to move has no legal move, at any depth and however many are asked
//    for: a checkmate reached by moves, and a stalemate from a FEN
#[test]
fn no_moves_at_checkmate_or_stalemate() {
    let mut mated = play(&FOOLS_MATE);
    assert!(mated.is_checkmate(), "the test's own check: fool's mate");
    let mut stalemate = parse(STALEMATE);
    assert!(
        stalemate.is_stalemate(),
        "the test's own check: {STALEMATE}"
    );
    let mut engine = AbEngine::new();
    for (context, pos) in [("fool's mate", &mated), ("stalemate", &stalemate)] {
        for d in [1, 3] {
            for n in [1, 5] {
                let answer = engine.get_moves(pos, n, Some(depth(d)));
                assert!(
                    answer.is_empty(),
                    "{context}, depth {d}, {n} asked: {:?}",
                    texts(&answer)
                );
            }
        }
    }
}

// 2. a game drawn by a rule still gets a move, because the position has legal moves: the engine
//    does not end games, whoever runs it does
#[test]
fn still_moves_when_the_game_is_drawn_by_a_rule() {
    let mut dance = KNIGHT_DANCE.to_vec();
    dance.extend(KNIGHT_DANCE);
    let repeated = play(&dance);
    assert!(
        repeated.is_threefold_repetition(),
        "the test's own check: {dance:?}"
    );
    let mut fifty = parse(FIFTY_MOVES);
    assert!(
        fifty.is_fifty_move_draw(),
        "the test's own check: {FIFTY_MOVES}"
    );
    let material = parse(KING_AND_BISHOP);
    assert!(
        material.is_insufficient_material(),
        "the test's own check: {KING_AND_BISHOP}"
    );
    let mut engine = AbEngine::new();
    for pos in [&repeated, &fifty, &material] {
        for d in [1, 2] {
            best(&mut engine, pos, d);
        }
    }
}

// 3. n moves: none when 0 are asked for, n different legal moves when the position has more, and
//    every legal move once when n is at least their number (up to usize::MAX)
#[test]
fn gives_n_different_legal_moves() {
    let mut engine = AbEngine::new();
    let kiwipete = parse(KIWIPETE);
    let none = engine.get_moves(&kiwipete, 0, Some(depth(2)));
    assert!(none.is_empty(), "0 asked: {:?}", texts(&none));

    let allowed = legal(&kiwipete);
    let answer = engine.get_moves(&kiwipete, 3, Some(depth(2)));
    let different: HashSet<Move> = answer.iter().copied().collect();
    assert!(
        answer.len() == 3 && different.len() == 3 && answer.iter().all(|mv| allowed.contains(mv)),
        "3 asked: {:?}",
        texts(&answer)
    );

    for fen in [START_FEN, ONE_LEGAL_MOVE] {
        let pos = parse(fen);
        let mut every = texts(&legal(&pos));
        every.sort();
        for n in [every.len(), every.len() + 1, usize::MAX] {
            let mut answer = texts(&engine.get_moves(&pos, n, Some(depth(2))));
            answer.sort();
            assert_eq!(answer, every, "{fen}, {n} asked");
        }
    }
}

// 4. the depth decides what the engine sees: at depth 1 its queen takes the pawn, at depth 2 it
//    sees the pawn take the queen back and leaves the pawn alone
#[test]
fn deeper_search_sees_the_recapture() {
    let pos = parse(POISONED_PAWN);
    let mut engine = AbEngine::new();
    assert_eq!(best(&mut engine, &pos, 1), "d1d5", "depth 1");
    for d in [2, 3] {
        assert_ne!(best(&mut engine, &pos, d), "d1d5", "depth {d}");
    }
}

// 5. the depth works set with set_limits too, and a depth passed to get_moves is for that search
//    only: afterwards the one from set_limits is used again
#[test]
fn depth_from_set_limits_and_from_get_moves() {
    let pos = parse(POISONED_PAWN);
    let takes = |answer: Vec<Move>| texts(&answer) == ["d1d5"];
    let mut engine = AbEngine::new();

    engine.set_limits(depth(1));
    assert!(takes(engine.get_moves(&pos, 1, None)), "set to depth 1");

    engine.set_limits(depth(2));
    assert!(!takes(engine.get_moves(&pos, 1, None)), "set to depth 2");
    assert!(
        takes(engine.get_moves(&pos, 1, Some(depth(1)))),
        "set to depth 2, depth 1 passed"
    );
    assert!(
        !takes(engine.get_moves(&pos, 1, None)),
        "set to depth 2, after depth 1 was passed once"
    );
}

// 6. it takes a hanging queen, at every depth
#[test]
fn takes_a_hanging_queen() {
    let pos = parse(HANGING_QUEEN);
    let mut engine = AbEngine::new();
    for d in 1..=3 {
        assert_eq!(best(&mut engine, &pos, d), "d1d5", "depth {d}");
    }
}

// 7. checkmate beats any material: it mates in one rather than take a free queen, at depth 1, 2
//    and 3 (the CE-12 "done when": depth 3 finds a mate in one)
#[test]
fn mates_rather_than_take_a_queen() {
    let pos = parse(MATE_OR_QUEEN);
    assert!(
        mates(&pos, find(&pos, "e1e8")),
        "the test's own check: Re8 mates"
    );
    let mut engine = AbEngine::new();
    for d in 1..=3 {
        let mv = best(&mut engine, &pos, d);
        assert!(
            mates(&pos, find(&pos, &mv)),
            "depth {d}: {mv} does not mate"
        );
    }
}

// 8. it does not win a bishop when that lets the opponent mate in one: any move it plays leaves
//    Black no mate in one (depth 2 and 3; depth 1 cannot see Black's answer)
#[test]
fn does_not_walk_into_a_mate_in_one() {
    let pos = parse(BISHOP_BAIT);
    let mut after_bait = pos.clone();
    after_bait.make_move(find(&pos, "c5b7"));
    assert!(
        has_mate_in_one(&after_bait),
        "the test's own check: after Nxb7 Black mates"
    );
    let mut engine = AbEngine::new();
    for d in [2, 3] {
        let mv = best(&mut engine, &pos, d);
        let mut after = pos.clone();
        after.make_move(find(&pos, &mv));
        assert!(
            !has_mate_in_one(&after),
            "depth {d}: after {mv} Black mates in one"
        );
    }
}

// 9. it finds a mate in two: its move leaves Black only replies that allow a mate in one, at depth
//    3 (exactly deep enough) and 4
#[test]
fn finds_a_mate_in_two() {
    let pos = parse(MATE_IN_TWO);
    assert!(
        !has_mate_in_one(&pos),
        "the test's own check: no mate in one in {MATE_IN_TWO}"
    );
    assert!(
        forces_mate_next_move(&pos, find(&pos, "b2b7")),
        "the test's own check: Rb7 mates in two"
    );
    let mut engine = AbEngine::new();
    for d in [3, 4] {
        let mv = best(&mut engine, &pos, d);
        assert!(
            forces_mate_next_move(&pos, find(&pos, &mv)),
            "depth {d}: {mv} does not mate in two"
        );
    }
}

// 10. it takes the fastest mate: with a mate in one on the board, deeper searches, which also see
//     slower mates, still play the mate in one
#[test]
fn takes_the_fastest_mate() {
    let pos = parse(FAST_MATE);
    assert!(
        mates(&pos, find(&pos, "b1b8")),
        "the test's own check: Rb8 mates"
    );
    let mut engine = AbEngine::new();
    for d in 1..=4 {
        let mv = best(&mut engine, &pos, d);
        assert!(
            mates(&pos, find(&pos, &mv)),
            "depth {d}: {mv} does not mate"
        );
    }
}

// 11. n moves come best first: the captures of the queen, the rook and the knight, in that order,
//     at depth 1 and 2; and at depth 2 still in that order when a capture that loses the queen is
//     also on the board
#[test]
fn moves_come_best_first() {
    let mut engine = AbEngine::new();
    let pos = parse(THREE_CAPTURES);
    for d in [1, 2] {
        let answer = engine.get_moves(&pos, 3, Some(depth(d)));
        assert_eq!(texts(&answer), ["b3a5", "f4d6", "h1h4"], "depth {d}");
    }
    let pos = parse(THREE_CAPTURES_AND_A_TRAP);
    let answer = engine.get_moves(&pos, 3, Some(depth(2)));
    assert_eq!(
        texts(&answer),
        ["b3a5", "f4d6", "h1h4"],
        "with the trap, depth 2"
    );
}

// 12. it keeps no game: asked about many positions one after another, it gives the same answers as
//     a new engine asked about each one alone
#[test]
fn answers_do_not_depend_on_earlier_questions() {
    let positions = [
        parse(START_FEN),
        parse(KIWIPETE),
        parse(POISONED_PAWN),
        parse(MATE_OR_QUEEN),
        parse(BISHOP_BAIT),
        parse(THREE_CAPTURES),
        play(&["e2e4"]),
    ];
    let mut reused = AbEngine::new();
    for d in [1, 2, 3] {
        for pos in &positions {
            let alone = AbEngine::new().get_moves(pos, 3, Some(depth(d)));
            let after_others = reused.get_moves(pos, 3, Some(depth(d)));
            assert_eq!(
                texts(&after_others),
                texts(&alone),
                "depth {d}, {}",
                pos.to_fen()
            );
        }
    }
}

// 13. with the default limits (1 second, no depth), never set and none passed, it still answers
//     with one legal move
#[test]
fn default_limits_still_give_a_legal_move() {
    let mut engine = AbEngine::new();
    for fen in [START_FEN, KIWIPETE] {
        let pos = parse(fen);
        let answer = engine.get_moves(&pos, 1, None);
        assert!(
            answer.len() == 1 && legal(&pos).contains(&answer[0]),
            "{fen}: {:?}",
            texts(&answer)
        );
    }
}
