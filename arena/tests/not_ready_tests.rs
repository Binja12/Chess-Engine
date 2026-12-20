//! # A player that is not ready gives no game (arena, Jira B3: the game loop and `new_game`)
//!
//! **What is tested.** `play_game(white, black, opening, time_control, store)` with players whose
//! `new_game()` says whether they can play, and `GameError::NotReady`.
//! - a player whose `new_game()` is `Err(problem)`: `play_game` is
//!   `Err(GameError::NotReady { player, problem })` with that player's name and its problem as it
//!   was given, nothing is saved, and no player is asked for a move. As White and as Black, with
//!   and without clocks, from an opening after which either side moves first;
//! - both players not ready: the error is about one of them, with its own problem;
//! - `GameError::NotReady` is written `NAME is not ready: PROBLEM`;
//! - both players ready: the game is played as before, each player told once that a new game
//!   starts before anybody is asked for a move, and the game is saved;
//! - a player that is not ready for one game does not change the games around it: the game
//!   before stays saved, and the game after is played when the player is ready again;
//! - an engine player is always ready.
//!
//! **How a game is checked.** The scripted players of this file write every call they get to one
//! shared log: that a new game starts, and every time they are asked for a move. A test tells each
//! player whether it is ready and which moves it plays.
//!
//! Run only these tests with `cargo test -p arena --test not_ready_tests`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arena::game::{Clock, EnginePlayer, GameError, Player, SideTime, TimeControl, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::SearchLimits;
use engine_random::RandomEngine;

/// The name of the scripted player that plays White.
const IVORY: &str = "Ivory";

/// The name of the scripted player that plays Black.
const EBONY: &str = "Ebony";

/// Fool's mate, `1. f3 e5 2. g4 Qh4#`: the shortest game, Black wins.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// White's moves of fool's mate.
const FOOLS_MATE_WHITE: [&str; 2] = ["f2f3", "g2g4"];

/// Black's moves of fool's mate.
const FOOLS_MATE_BLACK: [&str; 2] = ["e7e5", "d8h4"];

/// Black to move mates with `Ra1#` (a8a1): the white king is shut in by its own pawns.
const BLACK_MATES_IN_ONE: &str = "r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1";

// ---------- positions, moves and openings ----------

/// The position of `fen`.
fn position(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|error| panic!("{fen} must be a position: {error}"))
}

/// The legal move of `pos` written `text` in UCI form (`e2e4`, `c7c8q`). Panics when `pos` has no
/// such legal move: a test relies on a line that cannot be played.
fn legal(pos: &Position, text: &str) -> Move {
    // `legal_moves` plays each move to test it, so it needs a copy it may change
    let moves = legal_moves(&mut pos.clone());
    *moves
        .as_slice()
        .iter()
        .find(|mv| mv.to_string() == text)
        .unwrap_or_else(|| panic!("{text} must be a legal move in {}", pos.to_fen()))
}

/// The opening that plays `moves` (UCI text) from the position of `fen`. Every move must be legal.
fn opening(fen: &str, moves: &[&str]) -> Opening {
    let start = position(fen);
    let mut pos = start.clone();
    let mut played = Vec::new();
    for text in moves {
        let mv = legal(&pos, text);
        pos.make_move(mv);
        played.push(mv);
    }
    Opening::new(start, played)
}

/// The opening without moves from the normal start position.
fn from_start() -> Opening {
    opening(START_FEN, &[])
}

/// The moves of `record` as UCI text, in the order they were played.
fn played(record: &GameRecord) -> Vec<String> {
    record
        .moves()
        .iter()
        .map(|played| played.mv().to_string())
        .collect()
}

// ---------- the scripted player and its log ----------

/// One call a scripted player got.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    /// The player with this name was told a new game starts.
    NewGame(String),
    /// The player with this name was asked for a move.
    Asked(String),
}

/// Every call of a test, in order. Shared by both players of a game, so it also tells which of
/// the two was called when.
type Log = Arc<Mutex<Vec<Event>>>;

/// A new, empty log.
fn new_log() -> Log {
    Arc::new(Mutex::new(Vec::new()))
}

/// The calls of `log` from place `from` on.
fn events_since(log: &Log, from: usize) -> Vec<Event> {
    log.lock().expect("the log is not poisoned")[from..].to_vec()
}

/// How many calls `log` holds.
fn length(log: &Log) -> usize {
    log.lock().expect("the log is not poisoned").len()
}

/// How often a player was asked for a move in `events`.
fn asks(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, Event::Asked(_)))
        .count()
}

/// A player that says what its test told it to say when a new game starts, plays the legal moves
/// of a fixed script, one per ask, and writes every call to the log. When its script has run out
/// it answers with no move.
struct Scripted {
    name: String,
    /// What it says when a new game starts: ready, or what is wrong with it.
    ready: Result<(), String>,
    /// The moves it still has to play (UCI text), the next one first.
    script: VecDeque<&'static str>,
    log: Log,
}

impl Scripted {
    /// The player called `name` that is ready, plays `moves` (UCI text) in order and writes to
    /// `log`.
    fn plays(name: &str, log: &Log, moves: &[&'static str]) -> Scripted {
        Scripted {
            name: name.to_string(),
            ready: Ok(()),
            script: moves.iter().copied().collect(),
            log: Arc::clone(log),
        }
    }

    /// The player called `name` that is not ready because of `problem`, and would play `moves`
    /// if it were asked.
    fn not_ready(name: &str, log: &Log, problem: &str, moves: &[&'static str]) -> Scripted {
        Scripted {
            ready: Err(problem.to_string()),
            ..Scripted::plays(name, log, moves)
        }
    }

    /// From now on the player says `ready` when a new game starts.
    fn becomes(&mut self, ready: Result<(), String>) {
        self.ready = ready;
    }

    /// Gives the player a new script, for its next game.
    fn rescript(&mut self, moves: &[&'static str]) {
        self.script = moves.iter().copied().collect();
    }

    /// Writes one call to the log.
    fn write(&self, event: Event) {
        self.log
            .lock()
            .expect("the log is not poisoned")
            .push(event);
    }
}

impl Player for Scripted {
    fn name(&self) -> &str {
        &self.name
    }

    /// Writes the call to the log and says what its test told it to say.
    fn new_game(&mut self) -> Result<(), String> {
        self.write(Event::NewGame(self.name.clone()));
        self.ready.clone()
    }

    /// Writes the call to the log and plays the next move of its script.
    fn next_move(
        &mut self,
        pos: &Position,
        _start: &Position,
        _moves: &[Move],
        _clock: Option<Clock>,
    ) -> Option<Move> {
        self.write(Event::Asked(self.name.clone()));
        let text = self.script.pop_front()?;
        Some(legal(pos, text))
    }
}

// ---------- the store, the clocks and the checks ----------

/// A store that keeps the saved games in memory.
#[derive(Default)]
struct MemoryStore {
    saved: Vec<GameRecord>,
}

impl Store for MemoryStore {
    fn save_game(&mut self, game: &GameRecord) -> Result<(), StoreError> {
        self.saved.push(game.clone());
        Ok(())
    }

    fn games(&self) -> Result<Vec<GameRecord>, StoreError> {
        Ok(self.saved.clone())
    }
}

/// Clocks of ten seconds with one second back after every move, for both sides.
fn ten_seconds() -> TimeControl {
    let side = SideTime::new(Duration::from_secs(10), Duration::from_secs(1));
    TimeControl::new(side, side, Duration::ZERO)
}

/// The error of a game that must not have been played.
fn error_of(game: Result<GameRecord, GameError>) -> GameError {
    match game {
        Err(error) => error,
        Ok(record) => panic!(
            "no game may be played, but one ended in {:?} by {:?}",
            record.result(),
            record.reason()
        ),
    }
}

/// The error that says the player called `player` was not ready because of `problem`.
fn not_ready(player: &str, problem: &str) -> GameError {
    GameError::NotReady {
        player: player.to_string(),
        problem: problem.to_string(),
    }
}

/// Plays a game between `white` and `black`, one of which is not ready, and checks that it was
/// not played: the error is `expected`, nothing new is in `store`, and nobody was asked for a
/// move.
fn assert_no_game(
    white: &mut Scripted,
    black: &mut Scripted,
    opening: &Opening,
    time_control: Option<TimeControl>,
    store: &mut MemoryStore,
    log: &Log,
    expected: &GameError,
) {
    let saved_before = store.saved.len();
    let before = length(log);
    let game = play_game(white, black, opening, time_control, store);
    assert_eq!(&error_of(game), expected);
    assert_eq!(
        store.saved.len(),
        saved_before,
        "a game that was not played must not be saved"
    );
    let events = events_since(log, before);
    assert_eq!(
        asks(&events),
        0,
        "nobody may be asked for a move: {events:?}"
    );
}

// ---------- a player that is not ready ----------

// 1. White is not ready: the error names White and carries its problem as it was given, nothing
//    is saved and nobody is asked for a move.
#[test]
fn white_not_ready_gives_no_game() {
    let log = new_log();
    let mut white = Scripted::not_ready(IVORY, &log, "no answer to isready", &FOOLS_MATE_WHITE);
    let mut black = Scripted::plays(EBONY, &log, &FOOLS_MATE_BLACK);
    let mut store = MemoryStore::default();
    assert_no_game(
        &mut white,
        &mut black,
        &from_start(),
        None,
        &mut store,
        &log,
        &not_ready(IVORY, "no answer to isready"),
    );
    assert!(store.saved.is_empty());
}

// 2. Black is not ready: the error names Black and carries its problem, nothing is saved and
//    nobody is asked for a move, White neither.
#[test]
fn black_not_ready_gives_no_game() {
    let log = new_log();
    let mut white = Scripted::plays(IVORY, &log, &FOOLS_MATE_WHITE);
    let mut black = Scripted::not_ready(EBONY, &log, "the program is gone", &FOOLS_MATE_BLACK);
    let mut store = MemoryStore::default();
    assert_no_game(
        &mut white,
        &mut black,
        &from_start(),
        None,
        &mut store,
        &log,
        &not_ready(EBONY, "the program is gone"),
    );
    assert!(store.saved.is_empty());
}

// 3. The problem is carried as the player gave it, whatever its text: long, with colons and
//    quotes, with a line break, and empty.
#[test]
fn the_problem_is_carried_as_the_player_gave_it() {
    let problems = [
        "the program's output ended: it said \"Segmentation fault\" (code 139)",
        "engine sparring: no readyok within 15s",
        "two\nlines",
        "",
    ];
    for problem in problems {
        let log = new_log();
        let mut white = Scripted::plays(IVORY, &log, &FOOLS_MATE_WHITE);
        let mut black = Scripted::not_ready(EBONY, &log, problem, &FOOLS_MATE_BLACK);
        let mut store = MemoryStore::default();
        assert_no_game(
            &mut white,
            &mut black,
            &from_start(),
            None,
            &mut store,
            &log,
            &not_ready(EBONY, problem),
        );
    }
}

// 4. The same in a game with clocks.
#[test]
fn a_player_not_ready_gives_no_game_with_clocks_either() {
    for white_is_ready in [false, true] {
        let log = new_log();
        let mut white = Scripted::plays(IVORY, &log, &FOOLS_MATE_WHITE);
        let mut black = Scripted::plays(EBONY, &log, &FOOLS_MATE_BLACK);
        let expected = if white_is_ready {
            black.becomes(Err("no readyok".to_string()));
            not_ready(EBONY, "no readyok")
        } else {
            white.becomes(Err("no uciok".to_string()));
            not_ready(IVORY, "no uciok")
        };
        let mut store = MemoryStore::default();
        assert_no_game(
            &mut white,
            &mut black,
            &from_start(),
            Some(ten_seconds()),
            &mut store,
            &log,
            &expected,
        );
    }
}

// 5. Who moves first does not matter: after an opening with Black to move, and from a FEN with
//    Black to move, the player that is not ready gives no game, whether it would move first or
//    second.
#[test]
fn a_player_not_ready_gives_no_game_whoever_moves_first() {
    let openings = [
        opening(START_FEN, &["e2e4"]),
        opening(BLACK_MATES_IN_ONE, &[]),
        opening(START_FEN, &["e2e4", "e7e5"]),
    ];
    for opening in &openings {
        let log = new_log();
        let mut store = MemoryStore::default();

        let mut white = Scripted::not_ready(IVORY, &log, "white is gone", &[]);
        let mut black = Scripted::plays(EBONY, &log, &[]);
        assert_no_game(
            &mut white,
            &mut black,
            opening,
            None,
            &mut store,
            &log,
            &not_ready(IVORY, "white is gone"),
        );

        let mut white = Scripted::plays(IVORY, &log, &[]);
        let mut black = Scripted::not_ready(EBONY, &log, "black is gone", &[]);
        assert_no_game(
            &mut white,
            &mut black,
            opening,
            None,
            &mut store,
            &log,
            &not_ready(EBONY, "black is gone"),
        );
    }
}

// 6. Both players are not ready: no game, and the error is about one of the two, with that
//    player's own problem.
#[test]
fn both_not_ready_is_an_error_about_one_of_them() {
    let log = new_log();
    let mut white = Scripted::not_ready(IVORY, &log, "white's problem", &FOOLS_MATE_WHITE);
    let mut black = Scripted::not_ready(EBONY, &log, "black's problem", &FOOLS_MATE_BLACK);
    let mut store = MemoryStore::default();
    let game = play_game(&mut white, &mut black, &from_start(), None, &mut store);
    let error = error_of(game);
    assert!(
        error == not_ready(IVORY, "white's problem")
            || error == not_ready(EBONY, "black's problem"),
        "{error:?}"
    );
    assert!(store.saved.is_empty());
    assert_eq!(asks(&events_since(&log, 0)), 0);
}

// 7. The error is written `NAME is not ready: PROBLEM`: one made by hand, and the one a game
//    gives.
#[test]
fn not_ready_is_written_as_name_is_not_ready_problem() {
    assert_eq!(
        not_ready("stockfish1320", "no readyok within 15s").to_string(),
        "stockfish1320 is not ready: no readyok within 15s"
    );
    assert_eq!(
        not_ready("ab", "the program's output has ended").to_string(),
        "ab is not ready: the program's output has ended"
    );

    let log = new_log();
    let mut white = Scripted::not_ready(IVORY, &log, "it does not answer", &[]);
    let mut black = Scripted::plays(EBONY, &log, &[]);
    let mut store = MemoryStore::default();
    let game = play_game(&mut white, &mut black, &from_start(), None, &mut store);
    assert_eq!(
        error_of(game).to_string(),
        "Ivory is not ready: it does not answer"
    );
}

// ---------- players that are ready ----------

// 8. Both players are ready: the game is played as before. Each player is told once that a new
//    game starts, before anybody is asked for a move; then the players are asked in turn up to
//    the mate, and the game is saved.
#[test]
fn both_ready_the_game_is_played_as_before() {
    for time_control in [None, Some(ten_seconds())] {
        let log = new_log();
        let mut white = Scripted::plays(IVORY, &log, &FOOLS_MATE_WHITE);
        let mut black = Scripted::plays(EBONY, &log, &FOOLS_MATE_BLACK);
        let mut store = MemoryStore::default();
        let record = play_game(
            &mut white,
            &mut black,
            &from_start(),
            time_control,
            &mut store,
        )
        .unwrap_or_else(|error| panic!("the game must be played, but: {error}"));

        assert_eq!(record.white(), IVORY);
        assert_eq!(record.black(), EBONY);
        assert_eq!(record.result(), GameResult::BlackWins);
        assert_eq!(record.reason(), Reason::Checkmate);
        assert_eq!(played(&record), FOOLS_MATE);
        assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
        assert_eq!(played(&store.saved[0]), FOOLS_MATE);

        let events = events_since(&log, 0);
        assert_eq!(events.len(), 6, "{events:?}");
        let new_game = |name: &str| Event::NewGame(name.to_string());
        assert!(
            events[..2].contains(&new_game(IVORY)) && events[..2].contains(&new_game(EBONY)),
            "both players are told first that a new game starts: {events:?}"
        );
        let asked = |name: &str| Event::Asked(name.to_string());
        assert_eq!(
            events[2..],
            [asked(IVORY), asked(EBONY), asked(IVORY), asked(EBONY)],
            "then they are asked in turn, and never told a new game again"
        );
    }
}

// 9. A game that was not played leaves the games around it alone: the game before it stays
//    saved, and when the player is ready again the next game is played and saved.
#[test]
fn a_game_that_was_not_played_does_not_change_the_games_around_it() {
    let log = new_log();
    let mut white = Scripted::plays(IVORY, &log, &FOOLS_MATE_WHITE);
    let mut black = Scripted::plays(EBONY, &log, &FOOLS_MATE_BLACK);
    let mut store = MemoryStore::default();

    let first = play_game(&mut white, &mut black, &from_start(), None, &mut store)
        .unwrap_or_else(|error| panic!("the first game must be played, but: {error}"));
    assert_eq!(first.reason(), Reason::Checkmate);
    assert_eq!(store.saved.len(), 1);

    // the second game: Black is not ready any more
    white.rescript(&FOOLS_MATE_WHITE);
    black.rescript(&FOOLS_MATE_BLACK);
    black.becomes(Err("it went away".to_string()));
    assert_no_game(
        &mut white,
        &mut black,
        &from_start(),
        None,
        &mut store,
        &log,
        &not_ready(EBONY, "it went away"),
    );
    assert_eq!(store.saved.len(), 1, "the first game stays saved, alone");
    assert_eq!(played(&store.saved[0]), FOOLS_MATE);

    // the third game: Black is ready again
    black.becomes(Ok(()));
    white.rescript(&FOOLS_MATE_WHITE);
    black.rescript(&FOOLS_MATE_BLACK);
    let third = play_game(&mut white, &mut black, &from_start(), None, &mut store)
        .unwrap_or_else(|error| panic!("the third game must be played, but: {error}"));
    assert_eq!(third.reason(), Reason::Checkmate);
    assert_eq!(played(&third), FOOLS_MATE);
    assert_eq!(store.saved.len(), 2);
}

// 10. An engine player is always ready: `new_game()` is `Ok(())`, before the first game and
//     again after a move.
#[test]
fn an_engine_player_is_always_ready() {
    let limits = SearchLimits {
        depth: Some(1),
        nodes: None,
        time: None,
    };
    let mut engine = RandomEngine::new(7);
    let mut player = EnginePlayer::new(&mut engine, limits);
    assert_eq!(player.new_game(), Ok(()));
    assert_eq!(player.new_game(), Ok(()));

    let start = position(START_FEN);
    let answer = player.next_move(&start, &start, &[], None);
    assert!(answer.is_some(), "the engine must answer with a move");
    assert_eq!(player.new_game(), Ok(()));
}

// 11. A game between an engine player and a player that is not ready is not played either, and
//     the engine is not asked for a move: its next answer is still its first one.
#[test]
fn an_engine_player_against_a_player_that_is_not_ready_gives_no_game() {
    let limits = SearchLimits {
        depth: Some(1),
        nodes: None,
        time: None,
    };
    let start = position(START_FEN);
    // what the engine answers when the question in the start position is its first one
    let mut fresh = RandomEngine::new(11);
    let first_answer = EnginePlayer::new(&mut fresh, limits).next_move(&start, &start, &[], None);

    let log = new_log();
    let mut engine = RandomEngine::new(11);
    let mut white = EnginePlayer::new(&mut engine, limits);
    let mut black = Scripted::not_ready(EBONY, &log, "it never started", &[]);
    let mut store = MemoryStore::default();
    let game = play_game(&mut white, &mut black, &from_start(), None, &mut store);
    assert_eq!(error_of(game), not_ready(EBONY, "it never started"));
    assert!(store.saved.is_empty());
    assert_eq!(asks(&events_since(&log, 0)), 0);
    assert_eq!(
        white.next_move(&start, &start, &[], None),
        first_answer,
        "the engine was asked for a move in a game that was not played"
    );
}
