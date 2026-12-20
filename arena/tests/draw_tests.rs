//! # Drawing openings (arena)
//!
//! **What is tested.** `draw(openings, count, seed)`: `count` openings of a list, picked at
//! random. A match of 200 games draws 100 openings from the book and plays each with both colors.
//! - the answer has exactly `count` openings, each one of the list, none drawn twice;
//! - the same seed gives the same openings in the same order, every time;
//! - different seeds give different draws;
//! - the draw is random: it is not the start of the list, and every opening of a small list can
//!   come out, and can come out first;
//! - `count` equal to the length gives all openings, `count` 0 gives no openings (also for an
//!   empty list), `count` above the length gives `None`;
//! - seed 0 works like any other seed;
//! - the list that is drawn from is not changed.
//!
//! **The lists.** Every opening of a test list starts from the normal start position and has
//! three moves; no two openings of a list have the same moves, so an opening is known by its
//! moves.
//!
//! Run only these tests with `cargo test -p arena --test draw_tests`.

use arena::openings::{Opening, draw};
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use std::collections::HashSet;

/// How many openings the large test list has.
const LARGE: usize = 1_000;

/// How many openings are drawn from the large list: the openings of a match of 200 games.
const MATCH_OPENINGS: usize = 100;

/// A list of `count` openings that are all different: each starts from the normal start position
/// and plays its own three legal moves.
fn different_openings(count: usize) -> Vec<Opening> {
    let start = Position::from_fen(START_FEN).expect("the start position is a position");
    let mut openings = Vec::with_capacity(count);
    let mut pos = start.clone();
    let first_moves = legal_moves(&mut pos);
    for &first in first_moves.as_slice() {
        let undo_first = pos.make_move(first);
        let second_moves = legal_moves(&mut pos);
        for &second in second_moves.as_slice() {
            let undo_second = pos.make_move(second);
            let third_moves = legal_moves(&mut pos);
            for &third in third_moves.as_slice() {
                if openings.len() == count {
                    return openings;
                }
                openings.push(Opening::new(start.clone(), vec![first, second, third]));
            }
            pos.unmake_move(second, undo_second);
        }
        pos.unmake_move(first, undo_first);
    }
    assert_eq!(
        openings.len(),
        count,
        "the test list must have {count} openings"
    );
    openings
}

/// The moves of every opening of `openings`, in order: what tells the openings of a test list
/// apart.
fn move_lists(openings: &[Opening]) -> Vec<Vec<Move>> {
    openings
        .iter()
        .map(|opening| opening.moves().to_vec())
        .collect()
}

/// Checks that `drawn` is a draw of `count` openings from `list`: exactly `count` openings, each
/// one of `list`, and none of them twice.
fn assert_is_a_draw(drawn: &[Opening], list: &[Opening], count: usize) {
    assert_eq!(drawn.len(), count, "the draw must have {count} openings");
    let mut seen = HashSet::new();
    for opening in drawn {
        assert!(
            list.contains(opening),
            "a drawn opening must be one of the list: {opening:?}"
        );
        assert!(
            seen.insert(opening.moves().to_vec()),
            "an opening must not be drawn twice: {opening:?}"
        );
    }
}

// 1. The test lists are what the tests need: the asked number of openings, all different.
#[test]
fn the_test_lists_have_different_openings() {
    for count in [0, 1, 5, LARGE] {
        let list = different_openings(count);
        assert_eq!(list.len(), count);
        let different: HashSet<Vec<Move>> = move_lists(&list).into_iter().collect();
        assert_eq!(different.len(), count);
    }
}

// 2. A draw of 100 from 1,000 has exactly 100 openings, each one of the list, none twice.
#[test]
fn a_draw_has_count_openings_of_the_list_and_none_twice() {
    let list = different_openings(LARGE);
    for seed in [1, 2, 3, 42, 2024, u64::MAX] {
        let drawn = draw(&list, MATCH_OPENINGS, seed).expect("the list is large enough");
        assert_is_a_draw(&drawn, &list, MATCH_OPENINGS);
    }
}

// 3. Every count from 0 up to the length of a list gives a draw of that many openings.
#[test]
fn every_count_up_to_the_length_gives_that_many_openings() {
    let list = different_openings(12);
    for count in 0..=12 {
        for seed in 0..20 {
            let drawn = draw(&list, count, seed).expect("the list is large enough");
            assert_is_a_draw(&drawn, &list, count);
        }
    }
}

// 4. A drawn opening is the whole opening of the list: its start position and its moves.
#[test]
fn a_drawn_opening_has_its_start_and_its_moves() {
    let list = different_openings(30);
    let drawn = draw(&list, 10, 5).expect("the list is large enough");
    assert_eq!(drawn.len(), 10);
    for opening in &drawn {
        assert_eq!(opening.start().to_fen(), START_FEN);
        assert_eq!(opening.moves().len(), 3);
        let same = list
            .iter()
            .find(|of_list| of_list.moves() == opening.moves())
            .expect("a drawn opening must be one of the list");
        assert_eq!(opening, same);
    }
}

// 5. The same seed gives the same openings in the same order, every time.
#[test]
fn the_same_seed_gives_the_same_draw() {
    let list = different_openings(LARGE);
    for seed in [0, 1, 7, 123_456_789, u64::MAX] {
        let first = draw(&list, MATCH_OPENINGS, seed).expect("the list is large enough");
        for _ in 0..5 {
            let again = draw(&list, MATCH_OPENINGS, seed).expect("the list is large enough");
            assert_eq!(again, first, "seed {seed} must give the same draw again");
        }
    }
}

// 6. The same seed gives the same draw from an equal list built a second time.
#[test]
fn the_same_seed_gives_the_same_draw_from_an_equal_list() {
    let list = different_openings(LARGE);
    let equal_list = different_openings(LARGE);
    let first = draw(&list, MATCH_OPENINGS, 99).expect("the list is large enough");
    let second = draw(&equal_list, MATCH_OPENINGS, 99).expect("the list is large enough");
    assert_eq!(first, second);
}

// 7. Different seeds give different draws: no two of many seeds give the same 100 of 1,000.
#[test]
fn different_seeds_give_different_draws() {
    let list = different_openings(LARGE);
    let seeds = [0, 1, 2, 3, 4, 5, 10, 100, 1_000, 65_536, 1 << 40, u64::MAX];
    let draws: Vec<Vec<Opening>> = seeds
        .iter()
        .map(|&seed| draw(&list, MATCH_OPENINGS, seed).expect("the list is large enough"))
        .collect();
    for a in 0..seeds.len() {
        for b in a + 1..seeds.len() {
            assert_ne!(
                draws[a], draws[b],
                "seeds {} and {} must give different draws",
                seeds[a], seeds[b]
            );
        }
    }
}

// 8. Different seeds draw different openings, not only another order of the same ones.
#[test]
fn different_seeds_draw_different_openings() {
    let list = different_openings(LARGE);
    let one: HashSet<Vec<Move>> =
        move_lists(&draw(&list, MATCH_OPENINGS, 1).expect("the list is large enough"))
            .into_iter()
            .collect();
    let two: HashSet<Vec<Move>> =
        move_lists(&draw(&list, MATCH_OPENINGS, 2).expect("the list is large enough"))
            .into_iter()
            .collect();
    assert_ne!(one, two);
}

// 9. A draw from a large list is not its first `count` openings in order.
#[test]
fn a_draw_is_not_the_start_of_the_list() {
    let list = different_openings(LARGE);
    for seed in [0, 1, 2, 3, 42] {
        let drawn = draw(&list, MATCH_OPENINGS, seed).expect("the list is large enough");
        assert_ne!(
            drawn[..],
            list[..MATCH_OPENINGS],
            "seed {seed} must not give the start of the list"
        );
    }
}

// 10. A draw from a large list is not only openings of its first `count`, in any order.
#[test]
fn a_draw_reaches_beyond_the_start_of_the_list() {
    let list = different_openings(LARGE);
    let start: HashSet<Vec<Move>> = move_lists(&list[..MATCH_OPENINGS]).into_iter().collect();
    for seed in [0, 1, 2, 3, 42] {
        let drawn = draw(&list, MATCH_OPENINGS, seed).expect("the list is large enough");
        assert!(
            move_lists(&drawn)
                .iter()
                .any(|moves| !start.contains(moves)),
            "seed {seed} must draw an opening from beyond the first {MATCH_OPENINGS}"
        );
    }
}

// 11. A draw of all openings of a large list is not the list in its own order.
#[test]
fn a_draw_of_a_whole_large_list_is_in_another_order() {
    let list = different_openings(LARGE);
    let drawn = draw(&list, LARGE, 3).expect("the list is large enough");
    assert_is_a_draw(&drawn, &list, LARGE);
    assert_ne!(drawn, list);
}

// 12. Over many seeds, every opening of a 5-opening list is drawn at some point.
#[test]
fn every_opening_of_a_small_list_is_drawn_at_some_point() {
    let list = different_openings(5);
    let mut drawn_once: HashSet<Vec<Move>> = HashSet::new();
    for seed in 0..500 {
        let drawn = draw(&list, 2, seed).expect("the list is large enough");
        assert_is_a_draw(&drawn, &list, 2);
        drawn_once.extend(move_lists(&drawn));
    }
    assert_eq!(drawn_once.len(), 5, "each of the 5 openings must be drawn");
}

// 13. Over many seeds, every opening of a 5-opening list comes first at some point.
#[test]
fn every_opening_of_a_small_list_comes_first_at_some_point() {
    let list = different_openings(5);
    let mut first_once: HashSet<Vec<Move>> = HashSet::new();
    for seed in 0..500 {
        let drawn = draw(&list, 2, seed).expect("the list is large enough");
        first_once.insert(drawn[0].moves().to_vec());
    }
    assert_eq!(
        first_once.len(),
        5,
        "each of the 5 openings must come first"
    );
}

// 14. Over many seeds, every opening of a 5-opening list comes first when all 5 are drawn.
#[test]
fn every_opening_comes_first_at_some_point_when_the_whole_list_is_drawn() {
    let list = different_openings(5);
    let mut first_once: HashSet<Vec<Move>> = HashSet::new();
    for seed in 0..500 {
        let drawn = draw(&list, 5, seed).expect("the list is large enough");
        assert_is_a_draw(&drawn, &list, 5);
        first_once.insert(drawn[0].moves().to_vec());
    }
    assert_eq!(
        first_once.len(),
        5,
        "each of the 5 openings must come first"
    );
}

// 15. A count equal to the length gives all openings of the list.
#[test]
fn a_count_equal_to_the_length_gives_all_openings() {
    for length in [1, 2, 5, 40] {
        let list = different_openings(length);
        for seed in [0, 1, 77] {
            let drawn = draw(&list, length, seed).expect("the list is large enough");
            assert_is_a_draw(&drawn, &list, length);
            for opening in &list {
                assert!(drawn.contains(opening), "every opening must be in the draw");
            }
        }
    }
}

// 16. A count of 0 gives a draw with no openings.
#[test]
fn a_count_of_zero_gives_no_openings() {
    let list = different_openings(5);
    for seed in [0, 1, 77] {
        assert_eq!(draw(&list, 0, seed), Some(Vec::new()));
    }
}

// 17. A count of 0 from an empty list gives a draw with no openings.
#[test]
fn a_count_of_zero_from_an_empty_list_gives_no_openings() {
    for seed in [0, 1, 77] {
        assert_eq!(draw(&[], 0, seed), Some(Vec::new()));
    }
}

// 18. A count above the length gives nothing.
#[test]
fn a_count_above_the_length_gives_none() {
    let list = different_openings(5);
    for seed in [0, 1, 77] {
        assert_eq!(draw(&list, 6, seed), None);
        assert_eq!(draw(&list, 100, seed), None);
        assert_eq!(draw(&list, usize::MAX, seed), None);
    }
}

// 19. Any count above 0 from an empty list gives nothing.
#[test]
fn a_count_above_zero_from_an_empty_list_gives_none() {
    for seed in [0, 1, 77] {
        assert_eq!(draw(&[], 1, seed), None);
        assert_eq!(draw(&[], 100, seed), None);
    }
}

// 20. One opening drawn from a list of one opening is that opening.
#[test]
fn one_opening_from_a_list_of_one_is_that_opening() {
    let list = different_openings(1);
    for seed in [0, 1, 77] {
        assert_eq!(draw(&list, 1, seed), Some(list.clone()));
    }
}

// 21. Seed 0 works like any other seed: a draw of 100 different openings of the list, the same
//     every time, not the start of the list, and not the draw of another seed.
#[test]
fn seed_zero_works_like_any_other_seed() {
    let list = different_openings(LARGE);
    let drawn = draw(&list, MATCH_OPENINGS, 0).expect("the list is large enough");
    assert_is_a_draw(&drawn, &list, MATCH_OPENINGS);
    assert_eq!(draw(&list, MATCH_OPENINGS, 0), Some(drawn.clone()));
    assert_ne!(drawn[..], list[..MATCH_OPENINGS]);
    assert_ne!(Some(drawn), draw(&list, MATCH_OPENINGS, 1));
}

// 22. Seed 0 does not always give the same place of the list: over lists of 2 to 60 openings,
//     the one opening it draws is not at the same place in every list.
#[test]
fn seed_zero_does_not_always_pick_the_same_place() {
    let mut first_places = HashSet::new();
    for length in 2..=60 {
        let list = different_openings(length);
        let drawn = draw(&list, 1, 0).expect("the list is large enough");
        let place = list
            .iter()
            .position(|opening| *opening == drawn[0])
            .expect("a drawn opening must be one of the list");
        first_places.insert(place);
    }
    assert!(
        first_places.len() > 1,
        "seed 0 must not pick the same place of every list"
    );
}

// 23. The list that is drawn from is not changed.
#[test]
fn the_list_is_not_changed_by_a_draw() {
    let list = different_openings(50);
    let before = list.clone();
    let _ = draw(&list, 20, 9);
    assert_eq!(list, before);
}
