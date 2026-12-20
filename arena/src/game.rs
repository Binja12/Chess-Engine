//! One game between two players: the game loop.
//!
//! The loop only knows the [`Player`] contract. An engine plays through [`EnginePlayer`], which
//! only knows the `Engine` trait: in the arena program the engines are other programs behind it
//! (UCI); in tests and in training they are Rust code in the same program.

use std::fmt;
use std::time::{Duration, Instant};

use board::color::Color;
use board::movegen::legal_moves;
use board::moves::{Move, MoveList};
use board::position::Position;
use engine_api::{Engine, SearchLimits};

use crate::openings::Opening;
use crate::store::{GameRecord, GameResult, PlayedMove, Reason, Store, StoreError};

/// The clock of one side when the game starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideTime {
    /// The time the side starts with, for the whole game.
    pub time: Duration,
    /// The time it gets back after each of its moves.
    pub increment: Duration,
}

/// The clocks of a timed game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeControl {
    /// White's clock.
    pub white: SideTime,
    /// Black's clock.
    pub black: SideTime,
    /// How far below zero a clock may go before the side loses: for the delay between a program
    /// answering and the arena reading it. Zero means none.
    pub margin: Duration,
}

/// What a player is told about the clocks when it is asked for a move (UCI `go wtime btime winc
/// binc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// The time White has left.
    pub white_left: Duration,
    /// The time Black has left.
    pub black_left: Duration,
    /// What White gets back after each move.
    pub white_increment: Duration,
    /// What Black gets back after each move.
    pub black_increment: Duration,
}

/// Anyone who can play one side of a game: an engine now, a person later. The game loop only
/// knows this contract, so it does not change when a new kind of player is added.
pub trait Player {
    /// The player's name, as it is written in the game's record.
    fn name(&self) -> &str;

    /// Tells the player a new game starts: the next position comes from another game.
    fn new_game(&mut self);

    /// The player's move in `pos`, which carries the game's history. The call waits until the
    /// player has answered. `None` when it gives no move, which loses the game.
    ///
    /// `clock` is what both sides have left as the player is asked, or `None` in a game without
    /// clocks. The time until the answer comes off the player's own clock.
    fn next_move(&mut self, pos: &Position, clock: Option<Clock>) -> Option<Move>;
}

/// An engine as a player: on every move it is asked for its one best move, with its limits.
pub struct EnginePlayer<'a> {
    /// The engine that plays.
    pub engine: &'a mut dyn Engine,
    /// When each of its searches has to end.
    pub limits: SearchLimits,
}

impl Player for EnginePlayer<'_> {
    /// The engine's own name (`Engine::name`).
    fn name(&self) -> &str {
        self.engine.name()
    }

    /// Passes the new game on to the engine (UCI `ucinewgame`).
    fn new_game(&mut self) {
        self.engine.new_game();
    }

    /// The first move of the engine's answer when it is asked for one move with its limits. The
    /// clock is not used: the engine searches by its limits (a program behind UCI is told the
    /// clock by its adapter).
    fn next_move(&mut self, pos: &Position, _clock: Option<Clock>) -> Option<Move> {
        let answer = self.engine.get_moves(pos, 1, Some(self.limits));
        answer.first().copied()
    }
}

/// Why a game could not be played, or its openings not used.
#[derive(Debug, PartialEq, Eq)]
pub enum GameError {
    /// The game is already over after the opening's moves. Holds the opening's place in the
    /// list, counted from 1 (`play_game` has one opening, so it says 1).
    OpeningEndsGame(usize),
    /// The finished game could not be saved.
    Store(StoreError),
}

impl fmt::Display for GameError {
    /// Writes the error as `opening 12: the game is already over after its moves`, or as the
    /// store's own text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GameError::OpeningEndsGame(place) => {
                write!(
                    f,
                    "opening {place}: the game is already over after its moves"
                )
            }
            GameError::Store(error) => write!(f, "{error}"),
        }
    }
}

/// Plays one game between `white` and `black` from `opening`, saves it in `store` and gives its
/// record: the players' names, the opening, the moves the players played with the time each
/// took, the result and the reason.
///
/// Both players are told a new game starts, then the side to move is asked for its move, in a
/// position that carries the game's history, and the loop waits for the answer. An answer that
/// is not a legal move, or no answer, loses the game.
///
/// With a `time_control` the loop is also the arbiter of the clocks: the time a player takes
/// comes off its clock, its increment is added after a move that came in time, and a move that
/// comes after its clock ran out loses the game, whatever the move is. Without one, the game has
/// no clocks.
pub fn play_game(
    white: &mut dyn Player,
    black: &mut dyn Player,
    opening: &Opening,
    time_control: Option<TimeControl>,
    store: &mut dyn Store,
) -> Result<GameRecord, GameError> {
    let mut pos = after_opening(opening);
    if ending(&mut pos).is_some() {
        return Err(GameError::OpeningEndsGame(1));
    }
    white.new_game();
    black.new_game();

    // what both sides have left, kept up to date move by move; `None` in a game without clocks
    let mut clock = time_control.map(|control| Clock {
        white_left: control.white.time,
        black_left: control.black.time,
        white_increment: control.white.increment,
        black_increment: control.black.increment,
    });
    let margin = time_control.map_or(Duration::ZERO, |control| control.margin);

    let mut moves = Vec::new();
    let (result, reason) = loop {
        if let Some(end) = ending(&mut pos) {
            break end;
        }
        let mover = pos.side_to_move();
        let asked = Instant::now();
        let answer = match mover {
            Color::White => white.next_move(&pos, clock),
            Color::Black => black.next_move(&pos, clock),
        };
        let used = asked.elapsed();
        // the clock comes first: a late answer loses whatever it is
        if let Some(clock) = &mut clock
            && !take_time(clock, mover, used, margin)
        {
            break (win_for(other(mover)), Reason::Timeout);
        }
        let Some(mv) = answer else {
            break (win_for(other(mover)), Reason::NoMove);
        };
        // a player can answer anything, so the move is looked up among the legal ones
        if !legal_moves(&mut pos).as_slice().contains(&mv) {
            break (win_for(other(mover)), Reason::IllegalMove);
        }
        pos.make_move(mv);
        moves.push(PlayedMove {
            mv,
            used,
            left: clock.map(|clock| match mover {
                Color::White => clock.white_left,
                Color::Black => clock.black_left,
            }),
        });
    };

    let record = GameRecord::new(
        white.name(),
        black.name(),
        opening.clone(),
        time_control,
        moves,
        result,
        reason,
    );
    store.save_game(&record).map_err(GameError::Store)?;
    Ok(record)
}

/// Checks `openings` before any game is played from them: the first one after whose moves the
/// game is already over is an error, with its place in the list counted from 1.
pub fn check_openings(openings: &[Opening]) -> Result<(), GameError> {
    for (place, opening) in openings.iter().enumerate() {
        if ending(&mut after_opening(opening)).is_some() {
            return Err(GameError::OpeningEndsGame(place + 1));
        }
    }
    Ok(())
}

/// Takes the time `used` for a move off the clock of `mover` and adds its increment. `false`
/// when the move came too late: it used more than the side had left plus `margin`, and the clock
/// is left as it was. A clock that went below zero inside the margin counts as zero.
fn take_time(clock: &mut Clock, mover: Color, used: Duration, margin: Duration) -> bool {
    let (left, increment) = match mover {
        Color::White => (&mut clock.white_left, clock.white_increment),
        Color::Black => (&mut clock.black_left, clock.black_increment),
    };
    if used > *left + margin {
        return false;
    }
    *left = left.saturating_sub(used) + increment;
    true
}

/// The position after the opening's moves, reached by playing them from its start position, so
/// it carries their history.
fn after_opening(opening: &Opening) -> Position {
    let mut pos = opening.start().clone();
    for &mv in opening.moves() {
        pos.make_move(mv);
    }
    pos
}

/// How the game in `pos` has ended, or `None` when it goes on. When several endings hold at once
/// the first of this order counts: no legal move (checkmate or stalemate), threefold repetition,
/// the 50-move rule, insufficient material. `pos` is unchanged afterwards.
fn ending(pos: &mut Position) -> Option<(GameResult, Reason)> {
    let legal: MoveList = legal_moves(pos);
    if legal.is_empty() {
        if pos.in_check() {
            // the side to move is mated: the side that just moved wins
            return Some((win_for(other(pos.side_to_move())), Reason::Checkmate));
        }
        return Some((GameResult::Draw, Reason::Stalemate));
    }
    if pos.is_threefold_repetition() {
        return Some((GameResult::Draw, Reason::Repetition));
    }
    if pos.is_fifty_move_draw() {
        return Some((GameResult::Draw, Reason::FiftyMoves));
    }
    if pos.is_insufficient_material() {
        return Some((GameResult::Draw, Reason::InsufficientMaterial));
    }
    None
}

/// The result in which `color` wins.
fn win_for(color: Color) -> GameResult {
    match color {
        Color::White => GameResult::WhiteWins,
        Color::Black => GameResult::BlackWins,
    }
}

/// The other color.
fn other(color: Color) -> Color {
    match color {
        Color::White => Color::Black,
        Color::Black => Color::White,
    }
}
