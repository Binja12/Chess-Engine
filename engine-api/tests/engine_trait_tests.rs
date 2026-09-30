//! # Engine trait (CE-10, subtasks CE-91 and CE-94)
//!
//! **What is tested.** What the `Engine` trait gives every engine, through an engine that writes
//! only the methods it must:
//! - `get_moves` answers exactly what `get_moves_with_info` answers, and throws the reports away;
//! - without versions of its own, an engine offers no settings, and `set_option` and `new_game`
//!   change nothing;
//! - an engine works behind `Box<dyn Engine>`, the way a program holds an engine it picks by name
//!   at startup (this compiles only while the trait has no generic methods).
//!
//! Run only these tests with `cargo test -p engine-api --test engine_trait_tests`.

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::{Engine, OptionValue, Score, SearchInfo, SearchLimits};

/// An engine with only the methods every engine must write: it answers with the first `n` legal
/// moves, after one report that shows them as its line.
struct Minimal;

impl Engine for Minimal {
    /// `Minimal`.
    fn name(&self) -> &str {
        "Minimal"
    }

    /// Does nothing.
    fn set_limits(&mut self, _limits: SearchLimits) {}

    /// The first `n` legal moves, after one report with them as its line.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        _limits: Option<SearchLimits>,
        report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        let moves: Vec<Move> = legal_moves(&mut pos.clone())
            .as_slice()
            .iter()
            .copied()
            .take(n)
            .collect();
        report(&SearchInfo {
            depth: 1,
            score: Score::Centipawns(0),
            nodes: 1,
            pv: moves.clone(),
        });
        moves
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

// 1. `get_moves` answers what `get_moves_with_info` answers, without the reports reaching anyone
#[test]
fn get_moves_is_get_moves_with_info_without_the_reports() {
    let mut engine = Minimal;
    let mut reports = 0;
    let with_info = engine.get_moves_with_info(&start(), 3, None, &mut |_| reports += 1);
    assert_eq!(reports, 1, "the test engine reports once");
    assert_eq!(with_info.len(), 3);
    assert_eq!(engine.get_moves(&start(), 3, None), with_info);
}

// 2. an engine that writes none of its own offers no settings, and `set_option` and `new_game`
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

// 3. an engine works behind `Box<dyn Engine>`, so a program can pick one by name at startup
#[test]
fn works_behind_box_dyn_engine() {
    let mut engine: Box<dyn Engine> = Box::new(Minimal);
    assert_eq!(engine.name(), "Minimal");
    assert_eq!(engine.get_moves(&start(), 1, None).len(), 1);
    let mut reports = Vec::new();
    engine.get_moves_with_info(&start(), 1, None, &mut |info| reports.push(info.clone()));
    assert_eq!(reports.len(), 1);
}
