//! # Engine trait (CE-10)
//!
//! **What is tested.** What the `Engine` trait gives every engine, through an engine that writes
//! only the methods it must:
//! - without versions of its own, an engine offers no settings, and `set_option` and `new_game`
//!   change nothing;
//! - an engine works behind `Box<dyn Engine>`, the way a program holds an engine it picks by name
//!   at startup (this compiles only while the trait has no generic methods).
//!
//! Run only these tests with `cargo test -p engine-api --test engine_trait_tests`.

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::{Engine, OptionValue, SearchLimits};

/// An engine with only the methods every engine must write: it answers with the first `n` legal
/// moves.
struct Minimal;

impl Engine for Minimal {
    /// `Minimal`.
    fn name(&self) -> &str {
        "Minimal"
    }

    /// Does nothing.
    fn set_limits(&mut self, _limits: SearchLimits) {}

    /// The first `n` legal moves.
    fn get_moves(&mut self, pos: &Position, n: usize, _limits: Option<SearchLimits>) -> Vec<Move> {
        legal_moves(&mut pos.clone())
            .as_slice()
            .iter()
            .copied()
            .take(n)
            .collect()
    }

    /// Always 0.
    fn get_eval(&mut self, _pos: &Position) -> i32 {
        0
    }
}

/// The start position.
fn start() -> Position {
    Position::from_fen(START_FEN).expect("the start FEN is valid")
}

// 1. an engine that writes none of its own offers no settings, and `set_option` and `new_game`
//    change nothing: it answers the same afterwards
#[test]
fn settings_and_new_game_do_nothing_by_default() {
    let mut engine = Minimal;
    assert!(engine.options().is_empty());
    let before = engine.get_moves(&start(), 5, None);
    engine.set_option("Hash", OptionValue::Spin(64));
    engine.new_game();
    assert_eq!(engine.get_moves(&start(), 5, None), before);
}

// 2. an engine works behind `Box<dyn Engine>`, so a program can pick one by name at startup
#[test]
fn works_behind_box_dyn_engine() {
    let mut engine: Box<dyn Engine> = Box::new(Minimal);
    assert_eq!(engine.name(), "Minimal");
    assert_eq!(engine.get_moves(&start(), 1, None).len(), 1);
}
