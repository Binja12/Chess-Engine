//! Tests of `clock_budget`, the thinking time for one move from the chess clock:
//! - the budget with and without an increment
//! - a budget of zero: exactly zero, would be negative, an empty clock, a clock below the increment
//! - a very large clock
//! - what holds for any input: never more than the clock, and the increment stays on the clock
//! - the value of `SAFETY_MARGIN`
//!
//! **Why this is a unit test.** `clock_budget` and `SAFETY_MARGIN` are crate-only (not part of the
//! public API), so the `uci/tests/` folder cannot reach them. This file is a test-only child module
//! of `clock` (`#[cfg(test)] mod tests;`), like `uci/src/parse/tests.rs`.
//!
//! Run only these: `cargo test -p uci clock::tests`

use std::time::Duration;

// everything in clock.rs, the private items too
use super::*;

/// The budget in milliseconds, for a clock and an increment in milliseconds.
fn budget_ms(remaining_ms: u64, increment_ms: u64) -> Duration {
    clock_budget(
        Duration::from_millis(remaining_ms),
        Duration::from_millis(increment_ms),
    )
}

/// Checks one row of the agreed table: (remaining, increment) gives the expected budget.
fn assert_budget(remaining_ms: u64, increment_ms: u64, expected_ms: u64) {
    assert_eq!(
        budget_ms(remaining_ms, increment_ms),
        Duration::from_millis(expected_ms),
        "remaining {remaining_ms} ms, increment {increment_ms} ms"
    );
}

// ---- the safety margin ----

#[test]
fn the_safety_margin_is_50_ms() {
    assert_eq!(SAFETY_MARGIN, Duration::from_millis(50));
}

// ---- a budget above zero ----

#[test]
fn without_an_increment_the_budget_is_a_tenth_of_the_clock_less_the_margin() {
    assert_budget(60_000, 0, 5_950);
}

#[test]
fn with_an_increment_the_budget_is_smaller_by_the_increment() {
    assert_budget(60_000, 1_000, 4_950);
    assert_budget(100_000, 1_000, 8_950);
}

#[test]
fn a_budget_just_above_zero_is_kept() {
    assert_budget(10_510, 1_000, 1);
    assert_budget(510, 0, 1);
}

// ---- a budget of zero ----

#[test]
fn a_budget_of_exactly_zero_is_zero() {
    assert_budget(10_500, 1_000, 0);
    assert_budget(500, 0, 0);
}

#[test]
fn a_budget_that_would_be_negative_is_zero() {
    assert_budget(5_000, 1_000, 0);
    assert_budget(400, 0, 0);
    // one step below the exactly-zero rows
    assert_budget(10_490, 1_000, 0);
    assert_budget(490, 0, 0);
}

#[test]
fn an_empty_clock_gives_zero() {
    assert_budget(0, 0, 0);
    assert_budget(0, 1_000, 0);
}

#[test]
fn a_clock_below_the_increment_gives_zero() {
    assert_budget(500, 1_000, 0);
    assert_budget(1, 1_000, 0);
    assert_budget(1_000, 60_000, 0);
}

#[test]
fn a_zero_budget_is_duration_zero() {
    assert_eq!(budget_ms(5_000, 1_000), Duration::ZERO);
    assert!(budget_ms(0, 0).is_zero());
}

// ---- a very large clock ----

#[test]
fn a_24_hour_clock_follows_the_same_rule() {
    let day_ms = 24 * 60 * 60 * 1_000;
    assert_budget(day_ms, 0, 8_639_950);
    assert_budget(day_ms, 1_000, 8_638_950);
}

#[test]
fn a_24_hour_increment_on_a_short_clock_gives_zero() {
    let day_ms = 24 * 60 * 60 * 1_000;
    assert_budget(60_000, day_ms, 0);
    assert_budget(0, day_ms, 0);
}

// ---- what holds for any input ----

/// Clock and increment values (ms) for the grid tests: zero, small, around the agreed examples,
/// values that are not a multiple of 10, and large ones.
const GRID_MS: [u64; 24] = [
    0,
    1,
    9,
    10,
    49,
    50,
    51,
    99,
    100,
    400,
    499,
    500,
    501,
    510,
    1_000,
    5_000,
    10_500,
    10_510,
    60_000,
    100_000,
    123_457,
    3_600_000,
    86_400_000,
    604_800_000,
];

#[test]
fn the_budget_is_never_more_than_the_clock() {
    for remaining_ms in GRID_MS {
        for increment_ms in GRID_MS {
            let remaining = Duration::from_millis(remaining_ms);
            let budget = budget_ms(remaining_ms, increment_ms);
            assert!(
                budget <= remaining,
                "remaining {remaining_ms} ms, increment {increment_ms} ms gave {budget:?}"
            );
        }
    }
}

#[test]
fn a_budget_above_zero_leaves_the_increment_on_the_clock() {
    for remaining_ms in GRID_MS {
        for increment_ms in GRID_MS {
            let remaining = Duration::from_millis(remaining_ms);
            let increment = Duration::from_millis(increment_ms);
            let budget = budget_ms(remaining_ms, increment_ms);
            if budget.is_zero() {
                continue;
            }
            // `budget <= remaining` is checked first so the subtraction below cannot panic
            assert!(
                budget <= remaining,
                "remaining {remaining_ms} ms, increment {increment_ms} ms gave {budget:?}"
            );
            assert!(
                remaining - budget >= increment,
                "remaining {remaining_ms} ms, increment {increment_ms} ms gave {budget:?}"
            );
        }
    }
}

#[test]
fn a_larger_increment_never_gives_a_larger_budget() {
    for remaining_ms in GRID_MS {
        let mut previous = budget_ms(remaining_ms, 0);
        for increment_ms in GRID_MS {
            let budget = budget_ms(remaining_ms, increment_ms);
            assert!(
                budget <= previous,
                "remaining {remaining_ms} ms: increment {increment_ms} ms gave {budget:?}, \
                 a smaller increment gave {previous:?}"
            );
            previous = budget;
        }
    }
}

#[test]
fn a_larger_clock_never_gives_a_smaller_budget() {
    for increment_ms in GRID_MS {
        let mut previous = Duration::ZERO;
        for remaining_ms in GRID_MS {
            let budget = budget_ms(remaining_ms, increment_ms);
            assert!(
                budget >= previous,
                "increment {increment_ms} ms: remaining {remaining_ms} ms gave {budget:?}, \
                 a smaller clock gave {previous:?}"
            );
            previous = budget;
        }
    }
}
