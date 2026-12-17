//! # The engine against the minimax reference (CE-13)
//!
//! **What is tested.** `AbEngine` through the `Engine` trait against `AbEngine::minmax`, the
//! plain minimax search kept in the crate as a fixed reference. Both search the same position
//! live, to depth 3, and the answers are compared on 50 positions (the CE-13 "done when"):
//! - the same scores as the reference: the engine's 5 best moves are different legal moves, and
//!   their reference scores are the reference's 5 highest scores, in order. Where several moves
//!   have the same score, any of them is accepted;
//! - `get_moves` and `get_moves_with_info` both pass that check;
//! - the score the engine reports, when it is in centipawns, is the reference's highest score;
//! - fewer positions searched: the engine searches depth 1, then 2, then 3, and its reported
//!   positions count all three, so they are compared with the positions the reference searches at
//!   depths 1, 2 and 3 together. On every position the engine reports no more than that, and over
//!   the 50 positions together strictly fewer.
//!
//! **The 50 positions** are the same on every run: the 6 perft reference positions, hand-written
//! edge cases (few legal moves, one legal move, in check, Black to move, mates in one and two, a
//! side that gets mated, many equal moves, a promotion, a stalemate within reach), and positions
//! reached by random moves from the start position, 4 to 80 half-moves long, with fixed seeds.
//! Where a comment makes a claim about an edge case, a test checks it with the board crate's
//! rules, so a failure points at the engine, not at the position.
//!
//! Run only these tests with `cargo test -p engine-ab --test equivalence_tests`.
//!
//! **The two node counts for `CHANGELOG.md`** (the reference's positions at depths 1, 2 and 3
//! together, and the engine's) are printed by the node-count test. To see them:
//! `cargo test -p engine-ab --test equivalence_tests fewer_positions -- --nocapture`.

use std::collections::HashSet;

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_ab::AbEngine;
use engine_ab::line::{LineKeeper, NoLine};
use engine_api::{Engine, Score, SearchInfo, SearchLimits};

/// The depth of every search in this file, in half-moves.
const DEPTH: u32 = 3;

/// How many best moves the engine is asked for.
const N: usize = 5;

/// How many positions the comparison runs on.
const POSITIONS: usize = 50;

/// Kiwipete (perft position 2): a busy middlegame position, 48 legal moves.
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// Perft position 3: a rook endgame with pins and en passant, 14 legal moves.
const PERFT_3: &str = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";

/// Perft position 4: promotions, castling and a queen under attack, 6 legal moves (White is in
/// check).
const PERFT_4: &str = "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1";

/// Perft position 5: a pawn on d7 that can promote by capturing, 44 legal moves.
const PERFT_5: &str = "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8";

/// Perft position 6: a quiet, symmetrical middlegame, 46 legal moves.
const PERFT_6: &str = "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10";

/// Perft position 4 with the colors swapped: the same position with Black to move.
const PERFT_4_MIRRORED: &str = "r2q1rk1/pP1p2pp/Q4n2/bbp1p3/Np6/1B3NBn/pPPP1PPP/R3K2R b KQ - 0 1";

/// White has 3 legal moves, fewer than the 5 asked for: Ka2, h3 and h4 (the b8 rook covers the
/// b-file).
const THREE_LEGAL_MOVES: &str = "1r5k/8/8/8/8/8/7P/K7 w - - 0 1";

/// Black has a single legal move, h8h7: the g1 rook covers the whole g-file.
const ONE_LEGAL_MOVE: &str = "7k/8/5K2/8/8/8/8/6R1 b - - 0 1";

/// White is in check from the e7 rook, and can block with the bishop or the knight, or step aside.
const IN_CHECK: &str = "4k3/4r3/8/8/8/2N5/3P1P2/R3KB2 w - - 0 1";

/// White mates in one with Re8# (e1e8: the f7, g7 and h7 pawns block Black's king), or wins the
/// a5 queen with Nxa5 (b3a5).
const MATE_OR_QUEEN: &str = "6k1/5ppp/8/q7/8/1N6/6PP/4R2K w - - 0 1";

/// Black to move, and Black mates in one with Re1# (e8e1: the f2, g2 and h2 pawns block White's
/// king), or wins the a4 queen with Nxa4 (b6a4).
const BLACK_MATE_OR_QUEEN: &str = "4r2k/6pp/1n6/8/Q7/8/5PPP/6K1 b - - 0 1";

/// White mates in two with two rooks, and not in one: 1. Rb7 (or Ra7) Kg8 2. Ra8# (or Rb8#).
const MATE_IN_TWO: &str = "7k/8/8/8/8/8/1R6/R5K1 w - - 0 1";

/// Black to move gets mated on the next move whatever it does: after any move White has a mate in
/// one.
const MATED_NEXT_MOVE: &str = "7k/1R6/8/8/8/8/8/R5K1 b - - 1 1";

/// White's knight can take the b7 bishop (c5b7), but then Black mates with Ra1#: White's king is
/// shut in by its own f2, g2 and h2 pawns. White can be mated if it errs, and not otherwise.
const BISHOP_BAIT: &str = "r5k1/1b3ppp/8/2N5/8/8/5PPP/6K1 w - - 0 1";

/// Kings and all sixteen pawns on their first squares: nothing can be taken within three
/// half-moves, so many moves share a score (as in the start position).
const KINGS_AND_PAWNS: &str = "4k3/pppppppp/8/8/8/8/PPPPPPPP/4K3 w - - 0 1";

/// White's a7 pawn can promote now (a7a8), and Black's h2 pawn on the move after.
const PROMOTION: &str = "4k3/P7/8/8/8/8/7p/4K3 w - - 0 1";

/// White is a queen up and one move from stalemating Black: after Qg3 (g1g3) Black's king is not
/// in check and has no square.
const STALEMATE_IN_REACH: &str = "k7/8/1K6/8/8/8/8/6Q1 w - - 0 1";

/// The positions written by hand: the perft reference positions, then the edge cases.
const HAND_WRITTEN: [&str; 18] = [
    START_FEN,
    KIWIPETE,
    PERFT_3,
    PERFT_4,
    PERFT_5,
    PERFT_6,
    PERFT_4_MIRRORED,
    THREE_LEGAL_MOVES,
    ONE_LEGAL_MOVE,
    IN_CHECK,
    MATE_OR_QUEEN,
    BLACK_MATE_OR_QUEEN,
    MATE_IN_TWO,
    MATED_NEXT_MOVE,
    BISHOP_BAIT,
    KINGS_AND_PAWNS,
    PROMOTION,
    STALEMATE_IN_REACH,
];

/// The shortest and the longest random playout, in half-moves.
const SHORTEST_PLAYOUT: usize = 4;
const LONGEST_PLAYOUT: usize = 80;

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

/// Limits that search to `depth` half-moves and nothing else: no node or time limit.
fn depth(depth: u32) -> SearchLimits {
    SearchLimits {
        depth: Some(depth),
        nodes: None,
        time: None,
    }
}

/// The position after playing `mv` in `pos`.
fn after(pos: &Position, mv: Move) -> Position {
    let mut next = pos.clone();
    next.make_move(mv);
    next
}

/// Whether the side to move in `pos` has a mate in one.
fn has_mate_in_one(pos: &Position) -> bool {
    legal(pos)
        .into_iter()
        .any(|mv| after(pos, mv).is_checkmate())
}

/// Whether playing `mv` in `pos` forces mate on the next move: the opponent has at least one
/// reply, and after every reply there is a mate in one.
fn forces_mate_next_move(pos: &Position, mv: Move) -> bool {
    let next = after(pos, mv);
    let replies = legal(&next);
    !replies.is_empty()
        && replies
            .into_iter()
            .all(|reply| has_mate_in_one(&after(&next, reply)))
}

/// The next number of a small fixed pseudo-random sequence: the same `state` always gives the
/// same numbers, so the playouts are the same on every run.
fn next_random(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

/// The position after `length` pseudo-random legal moves from the start position, the sequence
/// chosen by `seed`. A playout that reaches a position without legal moves stops one move
/// earlier, so the position always has a legal move. The position is read back from its FEN: it
/// is exactly what a failure message shows, without the moves that led to it.
fn playout(seed: u64, length: usize) -> Position {
    let mut state = seed;
    let mut pos = parse(START_FEN);
    for _ in 0..length {
        let moves = legal(&pos);
        let mv = moves[(next_random(&mut state) % moves.len() as u64) as usize];
        let next = after(&pos, mv);
        if legal(&next).is_empty() {
            break;
        }
        pos = next;
    }
    parse(&pos.to_fen())
}

/// The 50 positions, the same on every run: the hand-written ones, then random playouts with
/// fixed seeds, their lengths spread evenly from the shortest to the longest.
fn positions() -> Vec<Position> {
    let mut all: Vec<Position> = HAND_WRITTEN.iter().map(|fen| parse(fen)).collect();
    let playouts = POSITIONS - all.len();
    for i in 0..playouts {
        let length = SHORTEST_PLAYOUT + i * (LONGEST_PLAYOUT - SHORTEST_PLAYOUT) / (playouts - 1);
        all.push(playout(2024 + i as u64, length));
    }
    all
}

/// Every legal move of `pos` with its minimax score searched `depth` half-moves deep (the root
/// move counts as one), from the side to move's point of view; and the number of positions
/// searched below the root.
fn minimax_scores(pos: &Position, depth: u32) -> (Vec<(Move, i32)>, u64) {
    let mut searched = pos.clone();
    let mut nodes = 0;
    let mut line = NoLine::new();
    let mut scores = Vec::new();
    for mv in legal(pos) {
        let undo = searched.make_move(mv);
        // the score after the move is from the opponent's view: negate it
        let score = -AbEngine::minmax(&mut searched, depth.max(1) - 1, 1, &mut line, &mut nodes);
        searched.unmake_move(mv, undo);
        scores.push((mv, score));
    }
    (scores, nodes)
}

/// The reference's answer for `pos`: every legal move with its score, and the number of positions
/// it searched. Panics unless it scored every legal move of `pos` exactly once.
fn reference(pos: &Position) -> (Vec<(Move, i32)>, u64) {
    let (scores, nodes) = minimax_scores(pos, DEPTH);
    let mut scored = texts(&scores.iter().map(|(mv, _)| *mv).collect::<Vec<Move>>());
    scored.sort();
    let mut every = texts(&legal(pos));
    every.sort();
    assert_eq!(
        scored,
        every,
        "the reference does not score every legal move once in {}",
        pos.to_fen()
    );
    (scores, nodes)
}

/// The number of positions the reference searches in `pos` at depths 1 to `DEPTH`, all together:
/// what the engine's node count, which covers every depth it searched, is compared with.
fn reference_nodes_of_all_depths(pos: &Position) -> u64 {
    (1..=DEPTH).map(|d| minimax_scores(pos, d).1).sum()
}

/// The reference's scores from highest to lowest.
fn highest_first(scores: &[(Move, i32)]) -> Vec<i32> {
    let mut sorted: Vec<i32> = scores.iter().map(|(_, score)| *score).collect();
    sorted.sort_by(|a, b| b.cmp(a));
    sorted
}

/// Panics unless `answer` is a right answer for the `N` best moves of `pos`: as many moves as
/// asked for (or every legal move when there are fewer), all different, all legal, and the
/// reference scores of the moves, in the order given, are the reference's highest scores in
/// order. `context` names the method that answered, for the failure message.
fn assert_same_scores(context: &str, pos: &Position, scores: &[(Move, i32)], answer: &[Move]) {
    let fen = pos.to_fen();
    let allowed = legal(pos);
    let different: HashSet<Move> = answer.iter().copied().collect();
    assert_eq!(
        answer.len(),
        N.min(allowed.len()),
        "{context}: {:?} is not the number of moves asked for in {fen}",
        texts(answer)
    );
    assert!(
        different.len() == answer.len() && answer.iter().all(|mv| allowed.contains(mv)),
        "{context}: {:?} are not different legal moves of {fen}",
        texts(answer)
    );
    let answered: Vec<i32> = answer
        .iter()
        .map(|mv| {
            scores
                .iter()
                .find(|(scored, _)| scored == mv)
                .map(|(_, score)| *score)
                .unwrap_or_else(|| {
                    panic!("{context}: the reference has no score for {mv} in {fen}")
                })
        })
        .collect();
    let expected = &highest_first(scores)[..answer.len()];
    assert_eq!(
        answered,
        expected,
        "{context}: the reference scores of {:?} are not the reference's highest scores, in {fen}",
        texts(answer)
    );
}

/// The engine's answer from `get_moves_with_info` for the `N` best moves of `pos` at `DEPTH`, and
/// its last report. Panics when it reports nothing.
fn answer_with_info(engine: &mut AbEngine, pos: &Position) -> (Vec<Move>, SearchInfo) {
    let mut last: Option<SearchInfo> = None;
    let answer =
        engine.get_moves_with_info(pos, N, Some(depth(DEPTH)), &mut |info: &SearchInfo| {
            last = Some(info.clone())
        });
    let info = last.unwrap_or_else(|| panic!("no report for {}", pos.to_fen()));
    (answer, info)
}

// 1. the comparison runs on exactly 50 positions, all different, and each has at least one legal
//    move; built twice, the list is the same
#[test]
fn fifty_different_positions_with_legal_moves() {
    let all = positions();
    assert_eq!(all.len(), POSITIONS, "the test's own check: 50 positions");
    for pos in &all {
        assert!(
            !legal(pos).is_empty(),
            "the test's own check: no legal move in {}",
            pos.to_fen()
        );
    }
    let fens: Vec<String> = all.iter().map(|pos| pos.to_fen()).collect();
    let different: HashSet<&String> = fens.iter().collect();
    assert_eq!(
        different.len(),
        POSITIONS,
        "the test's own check: a position appears twice in {fens:#?}"
    );
    let again: Vec<String> = positions().iter().map(|pos| pos.to_fen()).collect();
    assert_eq!(fens, again, "the test's own check: the same list every run");
}

// 2. the edge cases are what their comments say, by the board crate's rules
#[test]
fn edge_cases_are_what_they_claim() {
    for (fen, count) in [
        (START_FEN, 20),
        (KIWIPETE, 48),
        (PERFT_3, 14),
        (PERFT_4, 6),
        (PERFT_5, 44),
        (PERFT_6, 46),
        (PERFT_4_MIRRORED, 6),
        (THREE_LEGAL_MOVES, 3),
        (ONE_LEGAL_MOVE, 1),
    ] {
        assert_eq!(
            legal(&parse(fen)).len(),
            count,
            "the test's own check: {fen}"
        );
    }

    assert!(
        parse(IN_CHECK).in_check(),
        "the test's own check: {IN_CHECK}"
    );

    for (fen, mate) in [(MATE_OR_QUEEN, "e1e8"), (BLACK_MATE_OR_QUEEN, "e8e1")] {
        let pos = parse(fen);
        assert!(
            after(&pos, find(&pos, mate)).is_checkmate(),
            "the test's own check: {mate} mates in {fen}"
        );
    }
    assert!(
        BLACK_MATE_OR_QUEEN.contains(" b ") && PERFT_4_MIRRORED.contains(" b "),
        "the test's own check: Black to move"
    );

    let pos = parse(MATE_IN_TWO);
    assert!(
        !has_mate_in_one(&pos) && forces_mate_next_move(&pos, find(&pos, "b2b7")),
        "the test's own check: a mate in two and not in one in {MATE_IN_TWO}"
    );

    let pos = parse(MATED_NEXT_MOVE);
    assert!(
        legal(&pos)
            .into_iter()
            .all(|mv| has_mate_in_one(&after(&pos, mv))),
        "the test's own check: every move of {MATED_NEXT_MOVE} allows a mate in one"
    );

    let pos = parse(BISHOP_BAIT);
    let losing: Vec<Move> = legal(&pos)
        .into_iter()
        .filter(|mv| has_mate_in_one(&after(&pos, *mv)))
        .collect();
    assert!(
        losing.contains(&find(&pos, "c5b7")) && losing.len() < legal(&pos).len(),
        "the test's own check: Nxb7 allows a mate in one and some move does not, in {BISHOP_BAIT}"
    );

    let pos = parse(PROMOTION);
    assert!(
        legal(&pos).into_iter().any(|mv| mv.promotion().is_some()),
        "the test's own check: a promotion in {PROMOTION}"
    );

    let pos = parse(STALEMATE_IN_REACH);
    assert!(
        after(&pos, find(&pos, "g1g3")).is_stalemate(),
        "the test's own check: Qg3 stalemates in {STALEMATE_IN_REACH}"
    );
}

// 3. get_moves gives the same scores as the reference: on each of the 50 positions its 5 best
//    moves are different legal moves whose reference scores are the reference's 5 highest, in
//    order (any move among equal scores)
#[test]
fn get_moves_has_the_same_scores_as_the_reference() {
    let mut engine = AbEngine::new();
    for pos in positions() {
        let (scores, _) = reference(&pos);
        let answer = engine.get_moves(&pos, N, Some(depth(DEPTH)));
        assert_same_scores("get_moves", &pos, &scores, &answer);
    }
}

// 4. get_moves_with_info gives the same scores as the reference too, and the score it reports,
//    when it is in centipawns, is the reference's highest score (a mate score is not compared)
#[test]
fn get_moves_with_info_has_the_same_scores_as_the_reference() {
    let mut engine = AbEngine::new();
    for pos in positions() {
        let (scores, _) = reference(&pos);
        let (answer, info) = answer_with_info(&mut engine, &pos);
        assert_same_scores("get_moves_with_info", &pos, &scores, &answer);
        if let Score::Centipawns(reported) = info.score {
            assert_eq!(
                reported,
                highest_first(&scores)[0],
                "the reported score is not the reference's highest score in {}",
                pos.to_fen()
            );
        }
    }
}

// 5. fewer positions searched: on each of the 50 positions the engine reports no more positions
//    than the reference searched at depths 1, 2 and 3 together, and over all of them together
//    strictly fewer. Prints both totals (see them with `-- --nocapture`)
#[test]
fn fewer_positions_searched_than_the_reference() {
    let mut engine = AbEngine::new();
    let mut engine_total: u64 = 0;
    let mut reference_total: u64 = 0;
    for pos in positions() {
        let reference_nodes = reference_nodes_of_all_depths(&pos);
        let (_, info) = answer_with_info(&mut engine, &pos);
        assert!(
            info.nodes <= reference_nodes,
            "the engine searched {} positions, the reference {reference_nodes} at depths 1 to \
             {DEPTH} together, in {}",
            info.nodes,
            pos.to_fen()
        );
        engine_total += info.nodes;
        reference_total += reference_nodes;
    }
    println!(
        "CE-13 nodes at depths 1 to {DEPTH} together over {POSITIONS} positions: minimax \
         reference {reference_total}, engine {engine_total}"
    );
    assert!(
        engine_total < reference_total,
        "over the {POSITIONS} positions the engine searched {engine_total} positions, the \
         reference {reference_total} at depths 1 to {DEPTH} together"
    );
}
