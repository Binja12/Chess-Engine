//! # Search reports (CE-12)
//!
//! **What is tested.** `AbEngine` asked for its best moves in the two ways the `Engine` trait
//! offers, `get_moves` and `get_moves_with_info`, at fixed depths: the limits name a depth and
//! nothing else, so no time limit cuts a search short. The run flag is set to `true` before every
//! search, as the trait asks of the caller.
//! - both ways give the same moves in the same order, at depth 1, 2 and 3, for 1 move, 3 moves
//!   and more moves than the position has, whichever way is asked first;
//! - a search that has an answer reports at least once, and its last report describes the answer:
//!   the line starts with the first move returned, the depth is the one asked for, the line can
//!   be played move by move, it is as long as the depth unless the game ends inside it, and the
//!   nodes are the positions looked at (the legal moves at depth 1, more at depth 2);
//! - the score of the last report is the side to move's: 0 in the start position, the material
//!   left after winning a free queen, `Mate(1)` with a mate in one, `Mate(-1)` when mated on the
//!   opponent's next move, `Mate(2)` with a forced mate in two;
//! - nothing to answer means no moves and no report: checkmate, stalemate, 0 moves asked for;
//! - depth 0 is searched as depth 1;
//! - the depth from `set_limits` is used when a search is given none, and a depth given to one
//!   search is for that search only.
//!
//! Every position is checked in its test with the board crate's rules (CE-257): the mates, the
//! stalemate, the free capture, the numbers of legal moves. So a failure points at the engine,
//! not at the position.
//!
//! Run only these tests with `cargo test -p engine-ab --test info_tests`.

use std::sync::atomic::Ordering;

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_ab::AbEngine;
use engine_api::{Engine, Score, SearchInfo, SearchLimits};

/// Kiwipete (perft position 2): a busy middlegame position, 48 legal moves.
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// Fool's mate: after 1. f3 e5 2. g4 Qh4# White is checkmated.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// Fool's mate one move before its end: Black, to move, mates in one with Qh4# (d8h4).
const BEFORE_FOOLS_MATE: [&str; 3] = ["f2f3", "e7e5", "g2g4"];

/// Stalemate: Black's king is not in check, but the f7 queen and the g6 king cover every square
/// next to it.
const STALEMATE: &str = "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1";

/// Black has a single legal move, h8h7: the g1 rook covers the whole g-file.
const ONE_LEGAL_MOVE: &str = "7k/8/5K2/8/8/8/8/6R1 b - - 0 1";

/// Black's queen on d5 hangs: the d1 rook takes it for free (d1d5), and Black's king cannot take
/// back. White has a rook and Black a queen; after the capture White has a rook and Black
/// nothing, so White is a rook up: +500.
const WHITE_WINS_A_QUEEN: &str = "6k1/8/8/3q4/8/8/8/3R2K1 w - - 0 1";

/// The board after d1d5 in `WHITE_WINS_A_QUEEN`: a rook and the two kings.
const AFTER_WHITE_WINS_A_QUEEN: &str = "6k1/8/8/3R4/8/8/8/6K1";

/// The same with the colors swapped and Black to move: the d8 rook takes the d4 queen for free
/// (d8d4). After the capture Black is a rook up: +500 for Black, the side to move.
const BLACK_WINS_A_QUEEN: &str = "3r2k1/8/8/8/3Q4/8/8/6K1 b - - 0 1";

/// The board after d8d4 in `BLACK_WINS_A_QUEEN`: a rook and the two kings.
const AFTER_BLACK_WINS_A_QUEEN: &str = "6k1/8/8/8/3r4/8/8/6K1";

/// White's queen can take the d5 pawn (d1d5), but the e6 pawn takes the queen back: a pawn won at
/// depth 1, a queen for a pawn lost at depth 2.
const POISONED_PAWN: &str = "6k1/8/4p3/3p4/8/8/8/3Q2K1 w - - 0 1";

/// White mates in one with Re8# (e1e8: the f7, g7 and h7 pawns block Black's king), or wins the
/// a5 queen with Nxa5 (b3a5).
const MATE_OR_QUEEN: &str = "6k1/5ppp/8/q7/8/1N6/6PP/4R2K w - - 0 1";

/// White mates in one with Rb8# (the a7 rook covers the seventh rank), and has slower mates too.
const FAST_MATE: &str = "7k/R7/8/8/8/8/8/1R4K1 w - - 0 1";

/// Black has three legal moves (Kg8, a6, a5) and after each of them White mates with Rb8#: the
/// g6 king covers g7 and h7, the rook the eighth rank.
const MATED_NEXT_MOVE: &str = "7k/p7/6K1/8/8/8/8/1R6 b - - 0 1";

/// White mates in two with two rooks, and not in one: 1. Rb7 (or Ra7) Kg8 2. Ra8# (or Rb8#).
const MATE_IN_TWO: &str = "7k/8/8/8/8/8/1R6/R5K1 w - - 0 1";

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

/// Whether some line of at most `plies` moves from `pos` reaches a position with no legal move
/// (checkmate or stalemate): whether the game can end that soon.
fn game_can_end_within(pos: &Position, plies: u32) -> bool {
    let moves = legal(pos);
    if moves.is_empty() {
        return true;
    }
    plies > 0
        && moves.into_iter().any(|mv| {
            let mut after = pos.clone();
            after.make_move(mv);
            game_can_end_within(&after, plies - 1)
        })
}

/// Plays `line` from `pos`, checking each move against the legal moves when its turn comes.
/// Gives the position after the line, or the index of the first move that is not legal.
fn play_line(pos: &Position, line: &[Move]) -> Result<Position, usize> {
    let mut current = pos.clone();
    for (i, mv) in line.iter().enumerate() {
        if !legal(&current).contains(mv) {
            return Err(i);
        }
        current.make_move(*mv);
    }
    Ok(current)
}

/// The board part of the position's FEN (the piece placement, before the first space).
fn board_text(pos: &Position) -> String {
    pos.to_fen()
        .split(' ')
        .next()
        .expect("a FEN has a board part")
        .to_string()
}

/// Sets the engine's run flag to `true`, as the caller must before every search.
fn allow_search(engine: &AbEngine) {
    engine.run_flag().store(true, Ordering::Relaxed);
}

/// Asks with `get_moves`, the run flag set first.
fn ask(engine: &mut AbEngine, pos: &Position, n: usize, limits: Option<SearchLimits>) -> Vec<Move> {
    allow_search(engine);
    engine.get_moves(pos, n, limits)
}

/// Asks with `get_moves_with_info`, the run flag set first. Gives the moves and every report, in
/// the order they came.
fn ask_with_info(
    engine: &mut AbEngine,
    pos: &Position,
    n: usize,
    limits: Option<SearchLimits>,
) -> (Vec<Move>, Vec<SearchInfo>) {
    allow_search(engine);
    let mut reports = Vec::new();
    let answer = engine.get_moves_with_info(pos, n, limits, &mut |info: &SearchInfo| {
        reports.push(info.clone())
    });
    (answer, reports)
}

/// A new engine's answer for `n` moves in `pos` searched to `d`, with its last report. Panics
/// when there was no report.
fn answer_and_last_report(pos: &Position, n: usize, d: u32) -> (Vec<Move>, SearchInfo) {
    let (answer, mut reports) = ask_with_info(&mut AbEngine::new(), pos, n, Some(depth(d)));
    let last = reports.pop().unwrap_or_else(|| {
        panic!(
            "depth {d}, {n} asked: no report, answer {:?}, in {}",
            texts(&answer),
            pos.to_fen()
        )
    });
    (answer, last)
}

/// The last report of a new engine asked for its best move in `pos` searched to `d`.
fn last_report(pos: &Position, d: u32) -> SearchInfo {
    answer_and_last_report(pos, 1, d).1
}

/// Four kinds of position, each with its name: the start position (many moves are equally good),
/// a busy middlegame, a mate in one, a single legal move. Checks each with the board crate's
/// rules before giving it.
fn four_kinds_of_position() -> Vec<(&'static str, Position)> {
    let start = parse(START_FEN);
    assert_eq!(legal(&start).len(), 20, "the test's own check: start");
    let kiwipete = parse(KIWIPETE);
    assert_eq!(legal(&kiwipete).len(), 48, "the test's own check: Kiwipete");
    let mate = parse(MATE_OR_QUEEN);
    assert!(
        mates(&mate, find(&mate, "e1e8")),
        "the test's own check: Re8 mates in {MATE_OR_QUEEN}"
    );
    let single = parse(ONE_LEGAL_MOVE);
    assert_eq!(
        texts(&legal(&single)),
        ["h8h7"],
        "the test's own check: {ONE_LEGAL_MOVE}"
    );
    vec![
        ("start", start),
        ("Kiwipete", kiwipete),
        ("mate in one", mate),
        ("one legal move", single),
    ]
}

/// Positions with at least one legal move, each with its name: the four kinds, and a free queen,
/// a side mated next move and a mate in two. Checks that each has a legal move.
fn positions_with_an_answer() -> Vec<(&'static str, Position)> {
    let mut positions = four_kinds_of_position();
    positions.push(("free queen", parse(WHITE_WINS_A_QUEEN)));
    positions.push(("mated next move", parse(MATED_NEXT_MOVE)));
    positions.push(("mate in two", parse(MATE_IN_TWO)));
    for (name, pos) in &positions {
        assert!(
            !legal(pos).is_empty(),
            "the test's own check: {name} has a legal move"
        );
    }
    positions
}

// 1. both ways give the same moves in the same order: at depth 1, 2 and 3, for 1 move, 3 moves
//    and one more than the position has, in the start position (where many moves are equally
//    good), a busy middlegame, a mate in one and a position with a single legal move
#[test]
fn both_ways_give_the_same_moves() {
    for (name, pos) in four_kinds_of_position() {
        let more_than_legal = legal(&pos).len() + 1;
        for d in 1..=3 {
            for n in [1, 3, more_than_legal] {
                let plain = ask(&mut AbEngine::new(), &pos, n, Some(depth(d)));
                let (with_info, _) = ask_with_info(&mut AbEngine::new(), &pos, n, Some(depth(d)));
                assert_eq!(
                    texts(&with_info),
                    texts(&plain),
                    "{name}, depth {d}, {n} asked: get_moves_with_info (left) against get_moves \
                     (right)"
                );
            }
        }
    }
}

// 2. the order of asking does not matter: one engine asked one way and then the other, and
//    another asked in the opposite order, give four times the same answer, for every position and
//    depth one after another on the same two engines
#[test]
fn either_way_first_gives_the_same_moves() {
    let mut plain_first = AbEngine::new();
    let mut info_first = AbEngine::new();
    for d in 1..=3 {
        for (name, pos) in four_kinds_of_position() {
            let first_plain = ask(&mut plain_first, &pos, 3, Some(depth(d)));
            let (then_info, _) = ask_with_info(&mut plain_first, &pos, 3, Some(depth(d)));
            let (first_info, _) = ask_with_info(&mut info_first, &pos, 3, Some(depth(d)));
            let then_plain = ask(&mut info_first, &pos, 3, Some(depth(d)));
            let expected = texts(&first_plain);
            assert_eq!(
                texts(&then_info),
                expected,
                "{name}, depth {d}: get_moves_with_info after get_moves"
            );
            assert_eq!(
                texts(&first_info),
                expected,
                "{name}, depth {d}: get_moves_with_info asked first"
            );
            assert_eq!(
                texts(&then_plain),
                expected,
                "{name}, depth {d}: get_moves after get_moves_with_info"
            );
        }
    }
}

// 3. a search with an answer reports at least once, and its last report starts its line with the
//    first move returned and names the depth that was asked for
#[test]
fn last_report_names_the_best_move_and_the_depth() {
    for (name, pos) in positions_with_an_answer() {
        for d in 1..=3 {
            for n in [1, 3] {
                let (answer, last) = answer_and_last_report(&pos, n, d);
                assert!(
                    !answer.is_empty(),
                    "{name}, depth {d}, {n} asked: no moves returned"
                );
                assert_eq!(
                    last.pv.first().map(|mv| mv.to_string()),
                    Some(answer[0].to_string()),
                    "{name}, depth {d}, {n} asked: the line {:?} against the answer {:?}",
                    texts(&last.pv),
                    texts(&answer)
                );
                assert_eq!(
                    last.depth, d,
                    "{name}, depth {d}, {n} asked: reported depth"
                );
            }
        }
    }
}

// 4. the line of the last report can be played: from the position, each of its moves is legal
//    when its turn comes. It has at most as many moves as the depth, and fewer only when the game
//    ends inside it: the position after a shorter line has no legal move
#[test]
fn reported_line_is_playable_and_no_longer_than_the_depth() {
    for (name, pos) in positions_with_an_answer() {
        for d in 1..=3 {
            let last = last_report(&pos, d);
            let line = texts(&last.pv);
            let end = play_line(&pos, &last.pv).unwrap_or_else(|i| {
                panic!("{name}, depth {d}: move {i} of the line {line:?} is not legal in its turn")
            });
            assert!(
                last.pv.len() <= d as usize,
                "{name}, depth {d}: the line {line:?} is longer than the depth"
            );
            assert!(
                last.pv.len() == d as usize || legal(&end).is_empty(),
                "{name}, depth {d}: the line {line:?} is shorter than the depth and the game \
                 goes on after it"
            );
        }
    }
}

// 5. where no game can end inside the line, the line has exactly as many moves as the depth: the
//    start position and Kiwipete at depth 1, 2 and 3
#[test]
fn reported_line_is_as_long_as_the_depth() {
    for (name, fen) in [("start", START_FEN), ("Kiwipete", KIWIPETE)] {
        let pos = parse(fen);
        assert!(
            !game_can_end_within(&pos, 2),
            "the test's own check: no game ends within 2 moves of {name}"
        );
        for d in 1..=3 {
            let last = last_report(&pos, d);
            assert_eq!(
                last.pv.len(),
                d as usize,
                "{name}, depth {d}: the line {:?}",
                texts(&last.pv)
            );
        }
    }
}

// 6. at depth 1 the nodes of the last report are the legal moves of the position: the positions
//    looked at, without the position itself
#[test]
fn nodes_at_depth_one_are_the_legal_moves() {
    for (name, pos) in positions_with_an_answer() {
        let expected = legal(&pos).len() as u64;
        for n in [1, 3] {
            let (_, last) = answer_and_last_report(&pos, n, 1);
            assert_eq!(last.nodes, expected, "{name}, depth 1, {n} asked: nodes");
        }
    }
}

// 7. a deeper search looks at more positions: the nodes at depth 2 are more than at depth 1
#[test]
fn nodes_at_depth_two_are_more_than_at_depth_one() {
    let positions = [
        ("start", START_FEN),
        ("Kiwipete", KIWIPETE),
        ("one legal move", ONE_LEGAL_MOVE),
        ("free queen", WHITE_WINS_A_QUEEN),
    ];
    for (name, fen) in positions {
        let pos = parse(fen);
        assert!(
            !game_can_end_within(&pos, 1),
            "the test's own check: every move in {name} has a reply"
        );
        let shallow = last_report(&pos, 1).nodes;
        let deeper = last_report(&pos, 2).nodes;
        assert!(
            deeper > shallow,
            "{name}: {deeper} nodes at depth 2, {shallow} at depth 1"
        );
    }
}

// 8. the start position at depth 1 scores 0: after any first move both sides have the same
//    material
#[test]
fn start_position_scores_zero() {
    let pos = parse(START_FEN);
    assert_eq!(
        last_report(&pos, 1).score,
        Score::Centipawns(0),
        "start, depth 1"
    );
}

// 9. winning a queen for free scores the material left after the capture, for the side to move:
//    a rook up, +500, with White to move and with Black to move, at depth 1, 2 and 3
#[test]
fn free_queen_scores_the_material_after_the_capture() {
    let cases = [
        (WHITE_WINS_A_QUEEN, "d1d5", AFTER_WHITE_WINS_A_QUEEN),
        (BLACK_WINS_A_QUEEN, "d8d4", AFTER_BLACK_WINS_A_QUEEN),
    ];
    for (fen, capture, board_after) in cases {
        let pos = parse(fen);
        let mv = find(&pos, capture);
        let mut after = pos.clone();
        after.make_move(mv);
        assert!(
            mv.is_capture() && board_text(&after) == board_after,
            "the test's own check: {capture} leaves a rook and two kings in {fen}"
        );
        assert!(
            legal(&after).iter().all(|reply| !reply.is_capture()),
            "the test's own check: nothing takes back after {capture} in {fen}"
        );
        for d in 1..=3 {
            assert_eq!(
                last_report(&pos, d).score,
                Score::Centipawns(500),
                "{fen}, depth {d}"
            );
        }
    }
}

// 10. a mate in one for the side to move scores Mate(1), at depth 1, 2 and 3: with a queen to win
//     instead, with slower mates on the board too, and with Black to move
#[test]
fn mate_in_one_scores_mate_1() {
    let positions = [
        ("mate or queen", parse(MATE_OR_QUEEN)),
        ("fast mate", parse(FAST_MATE)),
        ("before fool's mate", play(&BEFORE_FOOLS_MATE)),
    ];
    for (name, pos) in positions {
        assert!(
            has_mate_in_one(&pos),
            "the test's own check: {name} has a mate in one"
        );
        for d in 1..=3 {
            assert_eq!(
                last_report(&pos, d).score,
                Score::Mate(1),
                "{name}, depth {d}"
            );
        }
    }
}

// 11. the side to move is mated on the opponent's next move whatever it plays: Mate(-1), at depth
//     2 and 3
#[test]
fn mated_next_move_scores_mate_minus_1() {
    let pos = parse(MATED_NEXT_MOVE);
    let moves = legal(&pos);
    assert_eq!(
        moves.len(),
        3,
        "the test's own check: three legal moves in {MATED_NEXT_MOVE}"
    );
    for mv in moves {
        let mut after = pos.clone();
        after.make_move(mv);
        assert!(
            has_mate_in_one(&after),
            "the test's own check: White mates after {mv} in {MATED_NEXT_MOVE}"
        );
    }
    for d in [2, 3] {
        assert_eq!(last_report(&pos, d).score, Score::Mate(-1), "depth {d}");
    }
}

// 12. a forced mate in two for the side to move scores Mate(2) at depth 3
#[test]
fn mate_in_two_scores_mate_2() {
    let pos = parse(MATE_IN_TWO);
    assert!(
        !has_mate_in_one(&pos),
        "the test's own check: no mate in one in {MATE_IN_TWO}"
    );
    assert!(
        forces_mate_next_move(&pos, find(&pos, "b2b7")),
        "the test's own check: Rb7 mates in two"
    );
    assert_eq!(last_report(&pos, 3).score, Score::Mate(2), "depth 3");
}

// 13. no legal move, nothing to answer: at checkmate and at stalemate both ways return no moves
//     and nothing is reported, at any depth and however many moves are asked for
#[test]
fn no_moves_and_no_report_at_checkmate_or_stalemate() {
    let mut mated = play(&FOOLS_MATE);
    assert!(mated.is_checkmate(), "the test's own check: fool's mate");
    let mut stalemate = parse(STALEMATE);
    assert!(
        stalemate.is_stalemate(),
        "the test's own check: {STALEMATE}"
    );
    let mut engine = AbEngine::new();
    for (name, pos) in [("fool's mate", &mated), ("stalemate", &stalemate)] {
        for d in [1, 3] {
            for n in [1, 5] {
                let plain = ask(&mut engine, pos, n, Some(depth(d)));
                assert!(
                    plain.is_empty(),
                    "{name}, depth {d}, {n} asked, get_moves: {:?}",
                    texts(&plain)
                );
                let (with_info, reports) = ask_with_info(&mut engine, pos, n, Some(depth(d)));
                assert!(
                    with_info.is_empty(),
                    "{name}, depth {d}, {n} asked, get_moves_with_info: {:?}",
                    texts(&with_info)
                );
                assert!(
                    reports.is_empty(),
                    "{name}, depth {d}, {n} asked: reported {reports:?}"
                );
            }
        }
    }
}

// 14. 0 moves asked for, nothing to answer: both ways return no moves and nothing is reported,
//     though the position has legal moves
#[test]
fn no_moves_and_no_report_when_none_are_asked_for() {
    let mut engine = AbEngine::new();
    for (name, pos) in four_kinds_of_position() {
        for d in [1, 2] {
            let plain = ask(&mut engine, &pos, 0, Some(depth(d)));
            assert!(
                plain.is_empty(),
                "{name}, depth {d}, get_moves: {:?}",
                texts(&plain)
            );
            let (with_info, reports) = ask_with_info(&mut engine, &pos, 0, Some(depth(d)));
            assert!(
                with_info.is_empty(),
                "{name}, depth {d}, get_moves_with_info: {:?}",
                texts(&with_info)
            );
            assert!(
                reports.is_empty(),
                "{name}, depth {d}: reported {reports:?}"
            );
        }
    }
}

// 15. depth 0 is searched as depth 1: both ways return one legal move, the same as at depth 1,
//     and the last report says depth 1
#[test]
fn depth_zero_is_searched_as_depth_one() {
    for (name, fen) in [("start", START_FEN), ("poisoned pawn", POISONED_PAWN)] {
        let pos = parse(fen);
        let allowed = legal(&pos);
        assert!(
            !allowed.is_empty(),
            "the test's own check: {name} has a legal move"
        );
        let at_depth_one = ask(&mut AbEngine::new(), &pos, 1, Some(depth(1)));

        let plain = ask(&mut AbEngine::new(), &pos, 1, Some(depth(0)));
        assert!(
            plain.len() == 1 && allowed.contains(&plain[0]),
            "{name}, depth 0, get_moves: {:?} is not one legal move",
            texts(&plain)
        );
        assert_eq!(
            texts(&plain),
            texts(&at_depth_one),
            "{name}, get_moves: depth 0 (left) against depth 1 (right)"
        );

        let (with_info, last) = answer_and_last_report(&pos, 1, 0);
        assert!(
            with_info.len() == 1 && allowed.contains(&with_info[0]),
            "{name}, depth 0, get_moves_with_info: {:?} is not one legal move",
            texts(&with_info)
        );
        assert_eq!(
            texts(&with_info),
            texts(&at_depth_one),
            "{name}, get_moves_with_info: depth 0 (left) against depth 1 (right)"
        );
        assert_eq!(last.depth, 1, "{name}, depth 0: reported depth");
    }
}

// 16. the depth from set_limits is used when a search is given none: the last report names it,
//     and the moves are those of a search given that depth. A depth given to one search is for
//     that search only: the next search without one uses the depth from set_limits again
#[test]
fn depth_from_set_limits_is_reported_when_none_is_passed() {
    for (name, fen) in [("start", START_FEN), ("poisoned pawn", POISONED_PAWN)] {
        let pos = parse(fen);
        assert!(
            !legal(&pos).is_empty(),
            "the test's own check: {name} has a legal move"
        );
        // the depth of the last report of a search, with the moves it returned
        let searched = |engine: &mut AbEngine, limits: Option<SearchLimits>, context: &str| {
            let (answer, reports) = ask_with_info(engine, &pos, 1, limits);
            let last = reports
                .last()
                .unwrap_or_else(|| panic!("{name}, {context}: no report"));
            (last.depth, texts(&answer))
        };
        // what a new engine answers when the depth is passed to the search
        let passed = |d: u32| texts(&ask(&mut AbEngine::new(), &pos, 1, Some(depth(d))));
        let mut engine = AbEngine::new();

        engine.set_limits(depth(2));
        let context = "set to depth 2";
        assert_eq!(
            searched(&mut engine, None, context),
            (2, passed(2)),
            "{name}, {context}"
        );
        assert_eq!(
            texts(&ask(&mut engine, &pos, 1, None)),
            passed(2),
            "{name}, {context}, get_moves"
        );

        let context = "set to depth 2, depth 1 passed";
        assert_eq!(
            searched(&mut engine, Some(depth(1)), context),
            (1, passed(1)),
            "{name}, {context}"
        );

        let context = "set to depth 2, after depth 1 was passed once";
        assert_eq!(
            searched(&mut engine, None, context),
            (2, passed(2)),
            "{name}, {context}"
        );

        engine.set_limits(depth(3));
        let context = "set to depth 3";
        assert_eq!(
            searched(&mut engine, None, context),
            (3, passed(3)),
            "{name}, {context}"
        );
    }
}
