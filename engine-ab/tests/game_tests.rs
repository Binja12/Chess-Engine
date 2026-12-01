//! # Games against the random engine (CE-12)
//!
//! **What is tested.** `AbEngine` at depth 2 plays whole games against `RandomEngine`, driven the
//! way the UCI binary will drive it: the test holds the game's position, reached by playing the
//! moves (so its history shows repetitions), and before every move asks the engine to move for
//! the side to move (`get_moves(&game, 1, ...)`).
//! - every move is legal, and there is one whenever the game goes on;
//! - every game ends by a game-over rule (CE-257);
//! - the alpha-beta engine never loses, with White or with Black.
//!
//! Game `n` is played against `RandomEngine::new(n)`, the alpha-beta engine White in odd games and
//! Black in even ones, so a failing game replays exactly: the message names it.
//!
//! Run only these tests with `cargo test -p engine-ab --test game_tests`.

use board::color::Color;
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_ab::AbEngine;
use engine_api::{Engine, SearchLimits};
use engine_random::RandomEngine;

/// How many games are played.
const GAMES: u64 = 10;

/// How deep the alpha-beta engine searches.
const DEPTH: u32 = 2;

/// Longer than any game can last (see the CE-9 self-play test): a game this long means a
/// game-over rule never fired.
const MAX_HALF_MOVES: usize = 12_000;

/// How a game ended, from the alpha-beta engine's side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Outcome {
    Won,
    Drawn,
    Lost,
}

/// The moves as UCI text (e.g. `e2e4`), for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// Whether the game in `pos` is over, by any game-over rule.
fn is_over(pos: &mut Position) -> bool {
    pos.is_checkmate()
        || pos.is_stalemate()
        || pos.is_threefold_repetition()
        || pos.is_fifty_move_draw()
        || pos.is_insufficient_material()
}

/// Plays game `seed`: the alpha-beta engine against `RandomEngine::new(seed)`, White when `seed`
/// is odd. Returns how it ended for the alpha-beta engine. Panics, naming the game, on an answer
/// that is not one legal move and on a game longer than `MAX_HALF_MOVES`.
fn play_game(seed: u64) -> Outcome {
    let ab_color = if seed % 2 == 1 {
        Color::White
    } else {
        Color::Black
    };
    let limits = SearchLimits {
        depth: Some(DEPTH),
        nodes: None,
        time: None,
    };
    let mut ab = AbEngine::new();
    ab.set_limits(limits);
    let mut random = RandomEngine::new(seed);
    let mut game = Position::from_fen(START_FEN).expect("the start FEN is valid");

    for _ in 0..MAX_HALF_MOVES {
        if is_over(&mut game) {
            return if !game.is_checkmate() {
                Outcome::Drawn
            } else if game.side_to_move() == ab_color {
                Outcome::Lost
            } else {
                Outcome::Won
            };
        }
        let ab_moves = game.side_to_move() == ab_color;
        let answer = if ab_moves {
            ab.get_moves(&game, 1, None)
        } else {
            random.get_moves(&game, 1, None)
        };
        let legal = legal_moves(&mut game);
        assert!(
            answer.len() == 1 && legal.as_slice().contains(&answer[0]),
            "game {seed}: {} answered {:?}, not one legal move in {}",
            if ab_moves { "alpha-beta" } else { "random" },
            texts(&answer),
            game.to_fen()
        );
        game.make_move(answer[0]);
    }
    panic!(
        "game {seed}: not over after {MAX_HALF_MOVES} half-moves, in {}",
        game.to_fen()
    );
}

// 1. the alpha-beta engine plays GAMES games against the random engine, each to its end, without
//    an illegal or missing move, and loses none of them
#[test]
fn never_loses_to_the_random_engine() {
    let results: Vec<Outcome> = (1..=GAMES).map(play_game).collect();
    for (game, result) in (1..=GAMES).zip(&results) {
        assert_ne!(
            *result,
            Outcome::Lost,
            "game {game}; all results: {results:?}"
        );
    }
}
