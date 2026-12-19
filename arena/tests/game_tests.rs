//! # One game between two engines (arena, Jira B1: the game loop on the Engine trait)
//!
//! **What is tested.** `play_game(white, black, opening, store)` and `check_openings(openings)`.
//! - every ending: checkmate by White and by Black, stalemate, the 50-move rule, threefold
//!   repetition, insufficient material, an answer that is not a legal move, and no answer while
//!   there are legal moves (the last two as White and as Black);
//! - a mate on the move that completes the 50 moves is a checkmate;
//! - the opening's moves are played first and are not in the record, the side to move after them
//!   is asked first (an odd number of moves, a FEN with Black to move), and positions of the
//!   opening count for the repetition;
//! - how the engines are driven: `new_game` once per engine before anybody is asked, one move
//!   asked per turn, each side with its own limits, a position that carries the game's history,
//!   and nobody asked once the game is over;
//! - the record: the engines' names (swapped when the colors are swapped), the opening, the
//!   engines' moves, the result and the reason; it is saved exactly once, and a store that fails
//!   is an error;
//! - an opening that already ends the game is an error of `play_game` (nobody asked, nothing
//!   saved) and of `check_openings`, which says its place in the list, counted from 1;
//! - real engines: the random engine against itself over many games, and Engine A at depth 2
//!   against the random engine with both colors.
//!
//! **How a game is checked.** The scripted engines of this file write every call they get to one
//! shared log. `play` runs a game with them and checks what holds for every game: the record has
//! the engines' names and the opening, it was saved once, `new_game` came first and once per
//! engine, and the engines were asked in turn, each time in the position the game had reached.
//! A scripted engine that is asked for more moves than its script has panics, so a game that
//! goes on after its end fails the test.
//!
//! Run only these tests with `cargo test -p arena --test game_tests`.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arena::game::{EnginePlayer, GameError, check_openings, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use board::color::Color;
use board::movegen::legal_moves;
use board::moves::{DOUBLE_PAWN_PUSH, Move, QUIET};
use board::piece::PieceKind;
use board::position::{Position, START_FEN};
use board::square::square_from_name;
use engine_ab::AbEngine;
use engine_api::{Engine, SearchInfo, SearchLimits};
use engine_random::RandomEngine;

/// The name of the scripted engine that usually plays White.
const IVORY: &str = "Ivory";

/// The name of the scripted engine that usually plays Black.
const EBONY: &str = "Ebony";

/// Fool's mate, `1. f3 e5 2. g4 Qh4#`: the shortest game, Black wins.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// Scholar's mate, `1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6 4. Qxf7#`: White wins.
const SCHOLARS_MATE: [&str; 7] = ["e2e4", "e7e5", "d1h5", "b8c6", "f1c4", "g8f6", "h5f7"];

/// Both sides move a knight out and back, twice: the start position is on the board for the third
/// time after the 8th move, and no position is there three times before that.
const KNIGHTS_OUT_AND_BACK_TWICE: [&str; 8] = [
    "g1f3", "g8f6", "f3g1", "f6g8", "g1f3", "g8f6", "f3g1", "f6g8",
];

/// White mates with `Ra8#` (a1a8): the black king is shut in by its own pawns.
const WHITE_MATES_IN_ONE: &str = "6k1/5ppp/8/8/8/8/8/R3K3 w - - 0 1";

/// The same mate in one, with 99 half-moves on the 50-move clock: `Ra8#` is the 100th.
const WHITE_MATES_IN_ONE_ON_THE_100TH: &str = "6k1/5ppp/8/8/8/8/8/R3K3 w - - 99 80";

/// Black to move mates with `Ra1#` (a8a1): the white king is shut in by its own pawns.
const BLACK_MATES_IN_ONE: &str = "r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1";

/// White mates by promoting: `c8=Q#` (c7c8q).
const WHITE_MATES_BY_PROMOTION: &str = "k7/2P5/1K6/8/8/8/8/8 w - - 0 1";

/// White stalemates Black with `Qg6` (g2g6): the king on h8 is not in check and cannot move.
const WHITE_STALEMATES_IN_ONE: &str = "7k/5K2/8/8/8/8/6Q1/8 w - - 0 1";

/// The position after that `Qg6`: Black to move is stalemated.
const BLACK_IS_STALEMATED: &str = "7k/5K2/6Q1/8/8/8/8/8 b - - 0 1";

/// 98 half-moves on the 50-move clock: two quiet moves (a1a2, e8e7) complete the 100.
const TWO_QUIET_MOVES_TO_FIFTY: &str = "4k3/8/8/8/8/8/8/R3K3 w - - 98 80";

/// The 50-move clock already at 100, and no mate: a draw.
const FIFTY_MOVES_ARE_OVER: &str = "4k3/8/8/8/8/8/R7/4K3 b - - 100 80";

/// 99 half-moves on the clock, and White has a pawn to push (a2a3), which starts the count again.
const PAWN_MOVE_ON_THE_100TH: &str = "4k3/8/8/8/8/8/P7/R3K3 w - - 99 80";

/// White takes the last piece with `Kxd2` (e1d2): only the two kings are left.
const WHITE_TAKES_THE_LAST_PIECE: &str = "4k3/8/8/8/8/8/3r4/4K3 w - - 0 1";

/// Only the two kings: nobody can mate.
const ONLY_KINGS: &str = "4k3/8/8/8/8/8/8/4K3 w - - 0 1";

/// The white knight on e2 is pinned by the rook on e8: it has no legal move.
const PINNED_KNIGHT: &str = "4r1k1/8/8/8/8/8/4N3/4K3 w - - 0 1";

/// The limits of both sides in the games where the limits do not matter.
const ANY_LIMITS: SearchLimits = SearchLimits {
    depth: Some(1),
    nodes: None,
    time: None,
};

/// How many games the random engine plays against itself.
const RANDOM_GAMES: u64 = 40;

// ---------- positions, moves and openings ----------

/// The position of `fen`.
fn position(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|error| panic!("{fen} must be a position: {error}"))
}

/// The index of the square called `name`, e.g. `e2`.
fn square(name: &str) -> u8 {
    square_from_name(name).unwrap_or_else(|| panic!("{name} must be a square"))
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

/// The position after `moves` from `start`: reached by playing them, so it carries their history.
fn position_after(start: &Position, moves: &[Move]) -> Position {
    let mut pos = start.clone();
    for &mv in moves {
        pos.make_move(mv);
    }
    pos
}

/// The moves as UCI text (e.g. `e2e4`), to compare and for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// The moves of `record` without their times, in the order they were played.
fn played(record: &GameRecord) -> Vec<Move> {
    record.moves().iter().map(|played| played.mv).collect()
}

/// True if the game in `pos` is over by any rule: checkmate, stalemate or one of the three draws.
fn is_over(pos: &mut Position) -> bool {
    pos.is_checkmate()
        || pos.is_stalemate()
        || pos.is_fifty_move_draw()
        || pos.is_threefold_repetition()
        || pos.is_insufficient_material()
}

// ---------- the scripted engine and its log ----------

/// One call an engine got.
#[derive(Clone, Debug)]
enum Event {
    /// `new_game` was called on the engine with this name.
    NewGame(String),
    /// The engine was asked for moves.
    Asked {
        /// The engine's name.
        engine: String,
        /// The position it was asked about, history included.
        position: Position,
        /// How many moves it was asked for.
        n: usize,
        /// The limits it was given.
        limits: Option<SearchLimits>,
    },
}

/// Every call the engines of a test got, in order. Shared by both engines of a game, so it also
/// tells which of the two was called first.
type Log = Arc<Mutex<Vec<Event>>>;

/// A new, empty log.
fn new_log() -> Log {
    Arc::new(Mutex::new(Vec::new()))
}

/// The events of `log` from place `from` on.
fn events_since(log: &Log, from: usize) -> Vec<Event> {
    log.lock().expect("the log is not poisoned")[from..].to_vec()
}

/// What a scripted engine answers when it is asked once.
#[derive(Clone, Debug)]
enum Answer {
    /// The legal move with this UCI text.
    Play(&'static str),
    /// Several legal moves, best first.
    Several(&'static [&'static str]),
    /// This move as it is, legal or not.
    Raw(Move),
    /// No move at all.
    Nothing,
}

/// An engine that answers from a fixed script, one answer per time it is asked, and writes every
/// call it gets to the log. It panics when it is asked after its script ran out.
struct Scripted {
    name: String,
    /// The answers it still has to give, the next one first.
    script: VecDeque<Answer>,
    log: Log,
    run_flag: Arc<AtomicBool>,
}

impl Scripted {
    /// The engine called `name` that gives `answers` in order and writes to `log`.
    fn new(name: &str, log: &Log, answers: Vec<Answer>) -> Scripted {
        Scripted {
            name: name.to_string(),
            script: answers.into(),
            log: Arc::clone(log),
            run_flag: Arc::new(AtomicBool::new(true)),
        }
    }

    /// The engine called `name` that plays the legal moves `moves` (UCI text) in order.
    fn plays(name: &str, log: &Log, moves: &[&'static str]) -> Scripted {
        let answers = moves.iter().map(|&text| Answer::Play(text)).collect();
        Scripted::new(name, log, answers)
    }

    /// Gives the engine a new script, for its next game.
    fn rescript(&mut self, moves: &[&'static str]) {
        self.script = moves.iter().map(|&text| Answer::Play(text)).collect();
    }
}

impl Engine for Scripted {
    fn name(&self) -> &str {
        &self.name
    }

    fn run_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.run_flag)
    }

    /// Writes the call to the log.
    fn new_game(&mut self) {
        let mut log = self.log.lock().expect("the log is not poisoned");
        log.push(Event::NewGame(self.name.clone()));
    }

    fn set_limits(&mut self, _limits: SearchLimits) {}

    /// Writes the call to the log and gives the next answer of the script.
    fn get_moves_with_info(
        &mut self,
        pos: &Position,
        n: usize,
        limits: Option<SearchLimits>,
        _report: &mut dyn FnMut(&SearchInfo),
    ) -> Vec<Move> {
        // the lock is given back before a panic below, so the log stays readable
        self.log
            .lock()
            .expect("the log is not poisoned")
            .push(Event::Asked {
                engine: self.name.clone(),
                position: pos.clone(),
                n,
                limits,
            });
        let Some(answer) = self.script.pop_front() else {
            panic!(
                "{} was asked for a move after its script ended, in {}",
                self.name,
                pos.to_fen()
            );
        };
        match answer {
            Answer::Play(text) => vec![legal(pos, text)],
            Answer::Several(moves) => moves.iter().map(|text| legal(pos, text)).collect(),
            Answer::Raw(mv) => vec![mv],
            Answer::Nothing => Vec::new(),
        }
    }

    fn get_eval(&mut self, _pos: &Position) -> i32 {
        0
    }
}

/// The two scripted engines that play `line` (UCI text) from a position with `first` to move:
/// White as `IVORY`, Black as `EBONY`, each with its own moves of the line.
fn engines_for(line: &[&'static str], first: Color, log: &Log) -> (Scripted, Scripted) {
    let every_second =
        |skip: usize| -> Vec<&'static str> { line.iter().copied().skip(skip).step_by(2).collect() };
    let (white_moves, black_moves) = match first {
        Color::White => (every_second(0), every_second(1)),
        Color::Black => (every_second(1), every_second(0)),
    };
    (
        Scripted::plays(IVORY, log, &white_moves),
        Scripted::plays(EBONY, log, &black_moves),
    )
}

// ---------- the stores ----------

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

/// What the failing store says is wrong.
const DISK_FULL: &str = "the disk is full";

/// A store that never saves: every `save_game` is an error. It counts how often it was tried.
#[derive(Default)]
struct FailingStore {
    tries: usize,
}

impl Store for FailingStore {
    fn save_game(&mut self, _game: &GameRecord) -> Result<(), StoreError> {
        self.tries += 1;
        Err(StoreError::new(DISK_FULL))
    }

    fn games(&self) -> Result<Vec<GameRecord>, StoreError> {
        Err(StoreError::new(DISK_FULL))
    }
}

// ---------- playing and checking a game ----------

/// Checks that two records are the same game: `GameRecord` has no `==` of its own.
fn assert_same_record(one: &GameRecord, other: &GameRecord) {
    assert_eq!(one.white(), other.white());
    assert_eq!(one.black(), other.black());
    assert_eq!(one.opening(), other.opening());
    assert_eq!(one.moves(), other.moves());
    assert_eq!(one.result(), other.result());
    assert_eq!(one.reason(), other.reason());
}

/// Plays one game with a store in memory and gives the answer of `play_game` and the store.
fn try_play(
    white: &mut dyn Engine,
    white_limits: SearchLimits,
    black: &mut dyn Engine,
    black_limits: SearchLimits,
    opening: &Opening,
) -> (Result<GameRecord, GameError>, MemoryStore) {
    let mut store = MemoryStore::default();
    let mut white = EnginePlayer {
        engine: white,
        limits: white_limits,
    };
    let mut black = EnginePlayer {
        engine: black,
        limits: black_limits,
    };
    let result = play_game(&mut white, &mut black, opening, None, &mut store);
    (result, store)
}

/// Plays one game that must end, between any two engines, and checks what holds for every game:
/// the record has the engines' names and the opening, and it was saved exactly once.
fn play_any(
    white: &mut dyn Engine,
    white_limits: SearchLimits,
    black: &mut dyn Engine,
    black_limits: SearchLimits,
    opening: &Opening,
) -> GameRecord {
    let white_name = white.name().to_string();
    let black_name = black.name().to_string();
    let (result, store) = try_play(white, white_limits, black, black_limits, opening);
    let record = result.expect("the game must end with a record");
    assert_eq!(record.white(), white_name);
    assert_eq!(record.black(), black_name);
    assert_eq!(record.opening(), opening);
    assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
    assert_same_record(&store.saved[0], &record);
    record
}

/// Plays one game between two scripted engines that write to `log`, with `ANY_LIMITS`, and checks
/// what `play_any` checks and that the engines were driven the right way (`assert_driven`).
fn play(white: &mut Scripted, black: &mut Scripted, opening: &Opening, log: &Log) -> GameRecord {
    // a log can hold several games: only the calls of this one are checked
    let before = log.lock().expect("the log is not poisoned").len();
    let record = play_any(white, ANY_LIMITS, black, ANY_LIMITS, opening);
    assert_driven(&events_since(log, before), opening, &record);
    record
}

/// Checks the calls two scripted engines with different names got during the game of `record`:
/// - `new_game` once per engine, before anybody was asked, and never again;
/// - one question per move of the record, plus the one that got no legal move when the game
///   ended that way, and none after the game ended;
/// - every question for one move, to the engine of the side to move, in the position the game
///   had reached (the opening's moves, then the moves played so far).
fn assert_driven(events: &[Event], opening: &Opening, record: &GameRecord) {
    assert!(events.len() >= 2, "new_game must be called on both engines");
    let mut started = Vec::new();
    for event in &events[..2] {
        match event {
            Event::NewGame(name) => started.push(name.as_str()),
            Event::Asked { engine, .. } => panic!("{engine} was asked before both new_game calls"),
        }
    }
    started.sort();
    let mut names = [record.white(), record.black()];
    names.sort();
    assert_eq!(started, names, "new_game must be called once per engine");

    let lost_by_its_answer = matches!(record.reason(), Reason::IllegalMove | Reason::NoMove);
    let questions = &events[2..];
    assert_eq!(
        questions.len(),
        record.moves().len() + lost_by_its_answer as usize,
        "one question per move, and none after the game ended"
    );
    let mut pos = position_after(opening.start(), opening.moves());
    for (place, event) in questions.iter().enumerate() {
        let Event::Asked {
            engine,
            position,
            n,
            ..
        } = event
        else {
            panic!("new_game must not be called again during the game");
        };
        let to_move = match pos.side_to_move() {
            Color::White => record.white(),
            Color::Black => record.black(),
        };
        assert_eq!(engine, to_move, "question {place} went to the wrong engine");
        assert_eq!(position.to_fen(), pos.to_fen(), "question {place}");
        assert_eq!(*n, 1, "an engine is asked for one move");
        if let Some(played) = record.moves().get(place) {
            pos.make_move(played.mv);
        }
    }
}

/// How many times the engine called `name` was asked for a move, by `events`.
fn times_asked(events: &[Event], name: &str) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, Event::Asked { engine, .. } if engine == name))
        .count()
}

/// Replays the game of `record` and checks it is a real game that ended by the rules:
/// - the game was not over after the opening, nor before any of its moves;
/// - every move is legal in the position it was played in;
/// - the reason really holds in the last position, and the result fits it: a checkmate is won by
///   the side that gave it, the four draws are draws. A game between engines that work never
///   ends by an illegal move or a missing move.
fn assert_ended_by_the_rules(record: &GameRecord, game: &str) {
    let opening = record.opening();
    let mut pos = position_after(opening.start(), opening.moves());
    for (place, mv) in played(record).into_iter().enumerate() {
        assert!(
            !is_over(&mut pos),
            "{game}: move {place} was played after the game was over, in {}",
            pos.to_fen()
        );
        assert!(
            legal_moves(&mut pos).as_slice().contains(&mv),
            "{game}: move {place}, {mv}, is not legal in {}",
            pos.to_fen()
        );
        pos.make_move(mv);
    }
    let end = pos.to_fen();
    match record.reason() {
        Reason::Checkmate => {
            assert!(pos.is_checkmate(), "{game}: no checkmate in {end}");
            // the side to move is mated, so the other side won
            let won = match pos.side_to_move() {
                Color::White => GameResult::BlackWins,
                Color::Black => GameResult::WhiteWins,
            };
            assert_eq!(record.result(), won, "{game}: the wrong winner in {end}");
        }
        Reason::Stalemate => {
            assert!(pos.is_stalemate(), "{game}: no stalemate in {end}");
            assert_eq!(record.result(), GameResult::Draw, "{game}");
        }
        Reason::FiftyMoves => {
            assert!(pos.is_fifty_move_draw(), "{game}: no 50-move draw in {end}");
            assert_eq!(record.result(), GameResult::Draw, "{game}");
        }
        Reason::Repetition => {
            assert!(
                pos.is_threefold_repetition(),
                "{game}: no threefold repetition in {end}"
            );
            assert_eq!(record.result(), GameResult::Draw, "{game}");
        }
        Reason::InsufficientMaterial => {
            assert!(
                pos.is_insufficient_material(),
                "{game}: enough material to mate in {end}"
            );
            assert_eq!(record.result(), GameResult::Draw, "{game}");
        }
        Reason::IllegalMove | Reason::NoMove | Reason::Timeout => {
            panic!("{game}: ended by {:?} in {end}", record.reason())
        }
    }
}

// ---------- the endings ----------

// 1. White gives checkmate (scholar's mate): White wins, and all seven moves are in the record.
#[test]
fn checkmate_by_white_is_a_win_for_white() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&SCHOLARS_MATE, Color::White, &log);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), SCHOLARS_MATE);
}

// 2. Black gives checkmate (fool's mate): Black wins.
#[test]
fn checkmate_by_black_is_a_win_for_black() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&FOOLS_MATE, Color::White, &log);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), FOOLS_MATE);
}

// 3. White's move leaves Black without a legal move and not in check: a draw by stalemate.
#[test]
fn stalemate_is_a_draw() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&["g2g6"], Color::White, &log);
    let record = play(
        &mut white,
        &mut black,
        &opening(WHITE_STALEMATES_IN_ONE, &[]),
        &log,
    );
    assert_eq!(record.result(), GameResult::Draw);
    assert_eq!(record.reason(), Reason::Stalemate);
    assert_eq!(texts(&played(&record)), ["g2g6"]);
}

// 4. The 100th half-move without a capture or a pawn move ends the game, and the 99th does not:
//    the clock starts at 98 and both sides play one quiet move.
#[test]
fn the_fifty_move_rule_is_a_draw() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&["a1a2", "e8e7"], Color::White, &log);
    let record = play(
        &mut white,
        &mut black,
        &opening(TWO_QUIET_MOVES_TO_FIFTY, &[]),
        &log,
    );
    assert_eq!(record.result(), GameResult::Draw);
    assert_eq!(record.reason(), Reason::FiftyMoves);
    assert_eq!(texts(&played(&record)), ["a1a2", "e8e7"]);
}

// 5. The start position comes back a third time on the 8th move: a draw by repetition, and not
//    before (the engines have no more moves than those eight).
#[test]
fn threefold_repetition_is_a_draw() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&KNIGHTS_OUT_AND_BACK_TWICE, Color::White, &log);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::Draw);
    assert_eq!(record.reason(), Reason::Repetition);
    assert_eq!(texts(&played(&record)), KNIGHTS_OUT_AND_BACK_TWICE);
}

// 6. The king takes the last piece: only the kings are left, a draw.
#[test]
fn insufficient_material_is_a_draw() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&["e1d2"], Color::White, &log);
    let record = play(
        &mut white,
        &mut black,
        &opening(WHITE_TAKES_THE_LAST_PIECE, &[]),
        &log,
    );
    assert_eq!(record.result(), GameResult::Draw);
    assert_eq!(record.reason(), Reason::InsufficientMaterial);
    assert_eq!(texts(&played(&record)), ["e1d2"]);
}

// 7. White answers with a move that is not legal (a pawn from e2 to e5): White loses, the move
//    is not in the record, and Black is never asked.
#[test]
fn an_illegal_move_by_white_loses_the_game() {
    let log = new_log();
    let not_legal = Move::new(square("e2"), square("e5"), QUIET);
    let mut white = Scripted::new(IVORY, &log, vec![Answer::Raw(not_legal)]);
    let mut black = Scripted::plays(EBONY, &log, &[]);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::IllegalMove);
    assert!(record.moves().is_empty());
    assert_eq!(times_asked(&events_since(&log, 0), EBONY), 0);
}

// 8. Black answers with a move that is not legal: Black loses, and the record holds the legal
//    moves played before it, without the illegal one.
#[test]
fn an_illegal_move_by_black_loses_the_game() {
    let log = new_log();
    let not_legal = Move::new(square("e7"), square("e4"), QUIET);
    let mut white = Scripted::plays(IVORY, &log, &["e2e4"]);
    let mut black = Scripted::new(EBONY, &log, vec![Answer::Raw(not_legal)]);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(record.reason(), Reason::IllegalMove);
    assert_eq!(texts(&played(&record)), ["e2e4"]);
}

// 9. White answers with no move while it has legal ones: White loses.
#[test]
fn no_move_by_white_loses_the_game() {
    let log = new_log();
    let mut white = Scripted::new(IVORY, &log, vec![Answer::Nothing]);
    let mut black = Scripted::plays(EBONY, &log, &[]);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::NoMove);
    assert!(record.moves().is_empty());
    assert_eq!(times_asked(&events_since(&log, 0), EBONY), 0);
}

// 10. Black answers with no move while it has legal ones: Black loses, and the moves played
//     before are in the record.
#[test]
fn no_move_by_black_loses_the_game() {
    let log = new_log();
    let mut white = Scripted::plays(IVORY, &log, &["e2e4", "d2d4"]);
    let mut black = Scripted::new(EBONY, &log, vec![Answer::Play("e7e5"), Answer::Nothing]);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(&played(&record)), ["e2e4", "e7e5", "d2d4"]);
}

// ---------- more about the endings ----------

// 11. The move that completes the 50 moves also mates: checkmate wins, it is not a draw.
#[test]
fn a_mate_on_the_move_that_completes_the_fifty_moves_is_a_checkmate() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&["a1a8"], Color::White, &log);
    let record = play(
        &mut white,
        &mut black,
        &opening(WHITE_MATES_IN_ONE_ON_THE_100TH, &[]),
        &log,
    );
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), ["a1a8"]);
}

// 12. A pawn move on the 100th half-move starts the count again: the game goes on (here until
//     Black gives no move).
#[test]
fn a_pawn_move_on_the_100th_half_move_is_not_a_draw() {
    let log = new_log();
    let mut white = Scripted::plays(IVORY, &log, &["a2a3"]);
    let mut black = Scripted::new(EBONY, &log, vec![Answer::Nothing]);
    let record = play(
        &mut white,
        &mut black,
        &opening(PAWN_MOVE_ON_THE_100TH, &[]),
        &log,
    );
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(&played(&record)), ["a2a3"]);
}

// 13. A move that leaves the mover's own king in check is not legal: the pinned knight moves away.
#[test]
fn a_move_that_leaves_the_own_king_in_check_loses_the_game() {
    let log = new_log();
    let pinned_knight_moves = Move::new(square("e2"), square("c3"), QUIET);
    let mut white = Scripted::new(IVORY, &log, vec![Answer::Raw(pinned_knight_moves)]);
    let mut black = Scripted::plays(EBONY, &log, &[]);
    let record = play(&mut white, &mut black, &opening(PINNED_KNIGHT, &[]), &log);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::IllegalMove);
    assert!(record.moves().is_empty());
}

// 14. A move of the other side's piece is not legal: Black answers with White's d2d4.
#[test]
fn a_move_of_the_other_sides_piece_loses_the_game() {
    let log = new_log();
    let whites_move = Move::new(square("d2"), square("d4"), DOUBLE_PAWN_PUSH);
    let mut white = Scripted::plays(IVORY, &log, &["e2e4"]);
    let mut black = Scripted::new(EBONY, &log, vec![Answer::Raw(whites_move)]);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(record.reason(), Reason::IllegalMove);
    assert_eq!(texts(&played(&record)), ["e2e4"]);
}

// 15. A promotion is played as the engine gave it: the new queen mates.
#[test]
fn a_promotion_can_give_checkmate() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&["c7c8q"], Color::White, &log);
    let record = play(
        &mut white,
        &mut black,
        &opening(WHITE_MATES_BY_PROMOTION, &[]),
        &log,
    );
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), ["c7c8q"]);
    assert_eq!(record.moves()[0].mv.promotion(), Some(PieceKind::Queen));
}

// 16. An engine that answers with several moves plays the first one.
#[test]
fn the_first_move_of_an_answer_is_played() {
    let log = new_log();
    let mut white = Scripted::new(
        IVORY,
        &log,
        vec![
            Answer::Several(&["f2f3", "a2a3", "e2e4"]),
            Answer::Play("g2g4"),
        ],
    );
    let mut black = Scripted::plays(EBONY, &log, &["e7e5", "d8h4"]);
    let record = play(&mut white, &mut black, &from_start(), &log);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), FOOLS_MATE);
}

// ---------- the opening ----------

// 17. The opening's moves are played before the engines are asked: White is first asked in the
//     position after them, and the record holds only the engines' moves.
#[test]
fn the_openings_moves_are_played_first_and_are_not_in_the_record() {
    let log = new_log();
    let opening = opening(START_FEN, &FOOLS_MATE[..2]);
    let (mut white, mut black) = engines_for(&FOOLS_MATE[2..], Color::White, &log);
    let record = play(&mut white, &mut black, &opening, &log);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), ["g2g4", "d8h4"]);
    assert_eq!(texts(record.opening().moves()), ["f2f3", "e7e5"]);

    let after_opening = position_after(opening.start(), opening.moves());
    let events = events_since(&log, 0);
    let Event::Asked {
        engine, position, ..
    } = &events[2]
    else {
        panic!("the third call must be the first question");
    };
    assert_eq!(engine, IVORY);
    assert_eq!(position.to_fen(), after_opening.to_fen());
}

// 18. After an opening with an odd number of moves it is Black's turn: Black is asked first.
#[test]
fn black_is_asked_first_after_an_opening_with_an_odd_number_of_moves() {
    let log = new_log();
    let opening = opening(START_FEN, &FOOLS_MATE[..1]);
    let (mut white, mut black) = engines_for(&FOOLS_MATE[1..], Color::Black, &log);
    let record = play(&mut white, &mut black, &opening, &log);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), ["e7e5", "g2g4", "d8h4"]);

    let events = events_since(&log, 0);
    assert!(matches!(&events[2], Event::Asked { engine, .. } if engine == EBONY));
    assert_eq!(times_asked(&events, EBONY), 2);
    assert_eq!(times_asked(&events, IVORY), 1);
}

// 19. A start position from a FEN with Black to move: Black is asked first, and here its one
//     move mates, so White is never asked.
#[test]
fn black_is_asked_first_from_a_fen_with_black_to_move() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&["a8a1"], Color::Black, &log);
    let record = play(
        &mut white,
        &mut black,
        &opening(BLACK_MATES_IN_ONE, &[]),
        &log,
    );
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(&played(&record)), ["a8a1"]);

    let events = events_since(&log, 0);
    assert_eq!(times_asked(&events, EBONY), 1);
    assert_eq!(times_asked(&events, IVORY), 0);
}

// 20. The positions of the opening count for the repetition: the start position is there twice
//     during the opening, so the engines' second move brings it a third time.
#[test]
fn positions_of_the_opening_count_for_the_repetition() {
    let log = new_log();
    let opening = opening(START_FEN, &KNIGHTS_OUT_AND_BACK_TWICE[..6]);
    let (mut white, mut black) = engines_for(&KNIGHTS_OUT_AND_BACK_TWICE[6..], Color::White, &log);
    let record = play(&mut white, &mut black, &opening, &log);
    assert_eq!(record.result(), GameResult::Draw);
    assert_eq!(record.reason(), Reason::Repetition);
    assert_eq!(texts(&played(&record)), ["f3g1", "f6g8"]);
}

// ---------- how the engines are driven ----------

// 21. Each engine gets the limits it was given, on every move, and not the other side's.
#[test]
fn each_engine_gets_its_own_limits_on_every_move() {
    let log = new_log();
    let white_limits = SearchLimits {
        depth: Some(3),
        nodes: None,
        time: None,
    };
    let black_limits = SearchLimits {
        depth: None,
        nodes: Some(500),
        time: Some(Duration::from_millis(250)),
    };
    let (mut white, mut black) = engines_for(&SCHOLARS_MATE, Color::White, &log);
    let record = play_any(
        &mut white,
        white_limits,
        &mut black,
        black_limits,
        &from_start(),
    );
    assert_eq!(record.reason(), Reason::Checkmate);

    let mut asked = 0;
    for event in events_since(&log, 0) {
        if let Event::Asked { engine, limits, .. } = event {
            let its_limits = if engine == IVORY {
                white_limits
            } else {
                black_limits
            };
            assert_eq!(limits, Some(its_limits), "the limits {engine} got");
            asked += 1;
        }
    }
    assert_eq!(asked, SCHOLARS_MATE.len());
}

// 22. The position an engine gets carries the game's history: it is the position reached by
//     playing the game's moves from the start, and a repetition can be seen from it.
#[test]
fn the_engines_get_a_position_that_carries_the_games_history() {
    let log = new_log();
    let opening = from_start();
    let (mut white, mut black) = engines_for(&KNIGHTS_OUT_AND_BACK_TWICE, Color::White, &log);
    let record = play(&mut white, &mut black, &opening, &log);
    assert_eq!(record.reason(), Reason::Repetition);

    let events = events_since(&log, 0);
    let questions = &events[2..];
    assert_eq!(questions.len(), 8);
    for (place, event) in questions.iter().enumerate() {
        let Event::Asked { position, .. } = event else {
            panic!("only questions after the two new_game calls");
        };
        // `==` on positions compares the history too
        let played = position_after(opening.start(), &played(&record)[..place]);
        assert_eq!(*position, played, "question {place}");
    }
    // from what Black got before the last move, that move is seen to repeat a third time
    let Some(Event::Asked { position, .. }) = questions.last() else {
        panic!("the last call must be a question");
    };
    let mut after_last = position.clone();
    after_last.make_move(legal(position, "f6g8"));
    assert!(after_last.is_threefold_repetition());
}

// 23. The history starts at the opening's start position, not after the opening's moves: with
//     the repetitions of the opening, Black can see that its move repeats a third time.
#[test]
fn the_history_the_engines_get_starts_at_the_openings_start() {
    let log = new_log();
    let opening = opening(START_FEN, &KNIGHTS_OUT_AND_BACK_TWICE[..6]);
    let (mut white, mut black) = engines_for(&KNIGHTS_OUT_AND_BACK_TWICE[6..], Color::White, &log);
    let record = play(&mut white, &mut black, &opening, &log);
    assert_eq!(record.reason(), Reason::Repetition);

    let events = events_since(&log, 0);
    let Some(Event::Asked { position, .. }) = events.last() else {
        panic!("the last call must be a question");
    };
    let mut all_moves = opening.moves().to_vec();
    all_moves.push(record.moves()[0].mv);
    assert_eq!(*position, position_after(opening.start(), &all_moves));
    let mut after_last = position.clone();
    after_last.make_move(legal(position, "f6g8"));
    assert!(after_last.is_threefold_repetition());
}

// 24. `new_game` is called once on each engine before anybody is asked, the engines are asked in
//     turn, and nobody is asked after the mate.
#[test]
fn new_game_comes_once_per_engine_and_nobody_is_asked_after_the_end() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&FOOLS_MATE, Color::White, &log);
    play(&mut white, &mut black, &from_start(), &log);

    let events = events_since(&log, 0);
    let calls: Vec<String> = events
        .iter()
        .map(|event| match event {
            Event::NewGame(name) => format!("new_game {name}"),
            Event::Asked { engine, .. } => format!("asked {engine}"),
        })
        .collect();
    let mut first_two = calls[..2].to_vec();
    first_two.sort();
    assert_eq!(first_two, ["new_game Ebony", "new_game Ivory"]);
    assert_eq!(
        calls[2..],
        ["asked Ivory", "asked Ebony", "asked Ivory", "asked Ebony"]
    );
}

// 25. An engine that is never asked (the other side lost on its first answer) still got its
//     `new_game`, once.
#[test]
fn an_engine_that_is_never_asked_still_gets_new_game() {
    let log = new_log();
    let mut white = Scripted::new(IVORY, &log, vec![Answer::Nothing]);
    let mut black = Scripted::plays(EBONY, &log, &["e7e5"]);
    play(&mut white, &mut black, &from_start(), &log);
    let events = events_since(&log, 0);
    let new_games = |name: &str| {
        events
            .iter()
            .filter(|event| matches!(event, Event::NewGame(engine) if engine == name))
            .count()
    };
    assert_eq!(new_games(IVORY), 1);
    assert_eq!(new_games(EBONY), 1);
    assert_eq!(times_asked(&events, EBONY), 0);
}

// 26. The same two engines with swapped colors: the names in the record are swapped, and each
//     engine gets a `new_game` for each game.
#[test]
fn swapped_colors_give_a_record_with_the_names_swapped() {
    let log = new_log();
    let mut alpha = Scripted::plays("Alpha", &log, &["f2f3", "g2g4"]);
    let mut beta = Scripted::plays("Beta", &log, &["e7e5", "d8h4"]);
    let first = play(&mut alpha, &mut beta, &from_start(), &log);
    assert_eq!(first.white(), "Alpha");
    assert_eq!(first.black(), "Beta");
    assert_eq!(first.result(), GameResult::BlackWins);

    alpha.rescript(&["e7e5", "d8h4"]);
    beta.rescript(&["f2f3", "g2g4"]);
    let second = play(&mut beta, &mut alpha, &from_start(), &log);
    assert_eq!(second.white(), "Beta");
    assert_eq!(second.black(), "Alpha");
    assert_eq!(second.result(), GameResult::BlackWins);

    let new_games = events_since(&log, 0)
        .iter()
        .filter(|event| matches!(event, Event::NewGame(_)))
        .count();
    assert_eq!(new_games, 4);
}

// ---------- saving ----------

// 27. The finished game is saved exactly once, and the saved record is the returned one.
#[test]
fn the_game_is_saved_once_and_is_the_returned_record() {
    let log = new_log();
    let opening = opening(START_FEN, &FOOLS_MATE[..1]);
    let (mut white, mut black) = engines_for(&FOOLS_MATE[1..], Color::Black, &log);
    let (result, store) = try_play(&mut white, ANY_LIMITS, &mut black, ANY_LIMITS, &opening);
    let record = result.expect("the game must end with a record");

    assert_eq!(store.saved.len(), 1);
    let saved = &store.saved[0];
    assert_eq!(saved.white(), IVORY);
    assert_eq!(saved.black(), EBONY);
    assert_eq!(saved.opening(), &opening);
    assert_eq!(texts(&played(saved)), ["e7e5", "g2g4", "d8h4"]);
    assert_eq!(saved.result(), GameResult::BlackWins);
    assert_eq!(saved.reason(), Reason::Checkmate);
    assert_same_record(saved, &record);
}

// 28. A game lost by an illegal move or a missing move is saved like any other game.
#[test]
fn a_game_lost_by_a_bad_answer_is_saved_too() {
    let not_legal = Move::new(square("e2"), square("e5"), QUIET);
    for (answer, reason) in [
        (Answer::Raw(not_legal), Reason::IllegalMove),
        (Answer::Nothing, Reason::NoMove),
    ] {
        let log = new_log();
        let mut white = Scripted::new(IVORY, &log, vec![answer]);
        let mut black = Scripted::plays(EBONY, &log, &[]);
        let (result, store) = try_play(
            &mut white,
            ANY_LIMITS,
            &mut black,
            ANY_LIMITS,
            &from_start(),
        );
        let record = result.expect("the game must end with a record");
        assert_eq!(record.reason(), reason);
        assert_eq!(store.saved.len(), 1);
        assert_same_record(&store.saved[0], &record);
    }
}

// 29. A store that cannot save gives the store's error, after one try and a game played to its
//     end.
#[test]
fn a_store_that_fails_is_an_error() {
    let log = new_log();
    let (mut white, mut black) = engines_for(&FOOLS_MATE, Color::White, &log);
    let mut store = FailingStore::default();
    let result = play_game(
        &mut EnginePlayer {
            engine: &mut white,
            limits: ANY_LIMITS,
        },
        &mut EnginePlayer {
            engine: &mut black,
            limits: ANY_LIMITS,
        },
        &from_start(),
        None,
        &mut store,
    );
    assert!(
        matches!(&result, Err(GameError::Store(error)) if *error == StoreError::new(DISK_FULL)),
        "{result:?}"
    );
    assert_eq!(store.tries, 1);
    let events = events_since(&log, 0);
    assert_eq!(times_asked(&events, IVORY), 2);
    assert_eq!(times_asked(&events, EBONY), 2);
}

// ---------- an opening that already ends the game ----------

/// One opening per way a game can be over after the opening's moves, with what it is.
fn openings_that_end_the_game() -> Vec<(&'static str, Opening)> {
    vec![
        ("checkmate", opening(START_FEN, &FOOLS_MATE)),
        ("stalemate", opening(BLACK_IS_STALEMATED, &[])),
        (
            "stalemate by its move",
            opening(WHITE_STALEMATES_IN_ONE, &["g2g6"]),
        ),
        ("50 moves", opening(FIFTY_MOVES_ARE_OVER, &[])),
        (
            "50 moves by its moves",
            opening(TWO_QUIET_MOVES_TO_FIFTY, &["a1a2", "e8e7"]),
        ),
        (
            "repetition",
            opening(START_FEN, &KNIGHTS_OUT_AND_BACK_TWICE),
        ),
        ("insufficient material", opening(ONLY_KINGS, &[])),
        (
            "insufficient by its move",
            opening(WHITE_TAKES_THE_LAST_PIECE, &["e1d2"]),
        ),
    ]
}

/// Openings after which the game goes on, some of them one move away from its end.
fn openings_that_do_not_end_the_game() -> Vec<Opening> {
    vec![
        from_start(),
        opening(START_FEN, &["e2e4", "e7e5", "g1f3"]),
        opening(START_FEN, &FOOLS_MATE[..3]),
        opening(START_FEN, &KNIGHTS_OUT_AND_BACK_TWICE[..7]),
        opening(WHITE_MATES_IN_ONE, &[]),
        opening(WHITE_MATES_IN_ONE_ON_THE_100TH, &[]),
        opening(TWO_QUIET_MOVES_TO_FIFTY, &["a1a2"]),
        opening(WHITE_STALEMATES_IN_ONE, &[]),
        opening(WHITE_TAKES_THE_LAST_PIECE, &[]),
        opening(BLACK_MATES_IN_ONE, &[]),
    ]
}

// 30. The test openings are what the tests need: over, or not over, after their moves.
#[test]
fn the_test_openings_are_over_or_not_as_they_say() {
    for (what, opening) in openings_that_end_the_game() {
        let mut pos = position_after(opening.start(), opening.moves());
        assert!(is_over(&mut pos), "{what}: {}", pos.to_fen());
    }
    for opening in openings_that_do_not_end_the_game() {
        let mut pos = position_after(opening.start(), opening.moves());
        assert!(!is_over(&mut pos), "{}", pos.to_fen());
    }
}

// 31. `play_game` from an opening that already ends the game is an error: no engine is asked and
//     nothing is saved.
#[test]
fn an_opening_that_ends_the_game_is_an_error_and_nobody_is_asked() {
    for (what, opening) in openings_that_end_the_game() {
        let log = new_log();
        let mut white = Scripted::plays(IVORY, &log, &[]);
        let mut black = Scripted::plays(EBONY, &log, &[]);
        let (result, store) = try_play(&mut white, ANY_LIMITS, &mut black, ANY_LIMITS, &opening);
        assert!(
            matches!(result, Err(GameError::OpeningEndsGame(1))),
            "{what}: {result:?}"
        );
        let events = events_since(&log, 0);
        assert_eq!(times_asked(&events, IVORY), 0, "{what}");
        assert_eq!(times_asked(&events, EBONY), 0, "{what}");
        assert!(store.saved.is_empty(), "{what}: nothing must be saved");
    }
}

// 32. A list of openings after which the game goes on is fine, also when an opening is one move
//     away from the end.
#[test]
fn a_list_of_good_openings_passes_the_check() {
    let good = openings_that_do_not_end_the_game();
    assert!(matches!(check_openings(&good), Ok(())));
    for opening in good {
        assert!(matches!(check_openings(&[opening]), Ok(())));
    }
}

// 33. An empty list is fine.
#[test]
fn an_empty_list_passes_the_check() {
    assert!(matches!(check_openings(&[]), Ok(())));
}

// 34. Every way an opening can end the game is found, alone in a list: it is opening 1.
#[test]
fn every_kind_of_ended_opening_fails_the_check() {
    for (what, bad) in openings_that_end_the_game() {
        let result = check_openings(&[bad]);
        assert!(
            matches!(result, Err(GameError::OpeningEndsGame(1))),
            "{what}: {result:?}"
        );
    }
}

// 35. A bad opening in the middle of a list is reported with its place, counted from 1; first
//     and last in the list too.
#[test]
fn a_bad_opening_is_reported_with_its_place_counted_from_one() {
    let good = openings_that_do_not_end_the_game();
    let bad = opening(START_FEN, &FOOLS_MATE);
    for place in 0..=good.len() {
        let mut list = good.clone();
        list.insert(place, bad.clone());
        let result = check_openings(&list);
        assert!(
            matches!(result, Err(GameError::OpeningEndsGame(found)) if found == place + 1),
            "the bad opening is number {}: {result:?}",
            place + 1
        );
    }
}

// 36. With two bad openings in a list, the first one is reported.
#[test]
fn the_first_of_two_bad_openings_is_reported() {
    let mut list = openings_that_do_not_end_the_game();
    list.insert(2, opening(ONLY_KINGS, &[]));
    list.insert(5, opening(START_FEN, &FOOLS_MATE));
    let result = check_openings(&list);
    assert!(
        matches!(result, Err(GameError::OpeningEndsGame(3))),
        "{result:?}"
    );
}

// 37. The list that is checked passes `play_game` too: a game can be played from every opening
//     that passes the check (here each ends at once, White or Black giving no move).
#[test]
fn a_game_can_be_played_from_every_opening_that_passes_the_check() {
    for opening in openings_that_do_not_end_the_game() {
        let log = new_log();
        let mut white = Scripted::new(IVORY, &log, vec![Answer::Nothing]);
        let mut black = Scripted::new(EBONY, &log, vec![Answer::Nothing]);
        let record = play(&mut white, &mut black, &opening, &log);
        assert_eq!(record.reason(), Reason::NoMove);
        assert!(record.moves().is_empty());
        // the side to move after the opening gave no move, so the other side won
        let to_move = position_after(opening.start(), opening.moves()).side_to_move();
        let won = match to_move {
            Color::White => GameResult::BlackWins,
            Color::Black => GameResult::WhiteWins,
        };
        assert_eq!(record.result(), won);
    }
}

// ---------- real engines ----------

// 38. The random engine against itself, game `n` with the seeds `n` and `n + 1000`: every game
//     ends by the rules (never by a bad answer), with a result that fits its reason, and the
//     games do not all end the same way.
#[test]
fn random_games_end_by_the_rules() {
    let mut reasons = HashSet::new();
    let mut results = HashSet::new();
    for seed in 1..=RANDOM_GAMES {
        let mut white = RandomEngine::new(seed);
        let mut black = RandomEngine::new(seed + 1_000);
        let record = play_any(
            &mut white,
            ANY_LIMITS,
            &mut black,
            ANY_LIMITS,
            &from_start(),
        );
        assert_eq!(record.white(), "Random");
        assert_eq!(record.black(), "Random");
        assert_ended_by_the_rules(&record, &format!("game {seed}"));
        reasons.insert(format!("{:?}", record.reason()));
        results.insert(format!("{:?}", record.result()));
    }
    assert!(
        reasons.len() >= 3,
        "{RANDOM_GAMES} random games must end in at least three ways: {reasons:?}"
    );
    assert!(
        results.len() >= 2,
        "{RANDOM_GAMES} random games must not all have the same result: {results:?}"
    );
}

// 39. Random games from an opening with moves, and from a FEN with Black to move, end by the
//     rules too.
#[test]
fn random_games_from_an_opening_end_by_the_rules() {
    let openings = [
        opening(START_FEN, &["e2e4", "e7e5", "g1f3"]),
        opening(BLACK_MATES_IN_ONE, &[]),
        opening(START_FEN, &KNIGHTS_OUT_AND_BACK_TWICE[..6]),
    ];
    for (place, opening) in openings.iter().enumerate() {
        for seed in 1..=5 {
            let mut white = RandomEngine::new(seed);
            let mut black = RandomEngine::new(seed + 1_000);
            let record = play_any(&mut white, ANY_LIMITS, &mut black, ANY_LIMITS, opening);
            assert_ended_by_the_rules(&record, &format!("opening {place}, game {seed}"));
        }
    }
}

// 40. Engine A at depth 2 against the random engine, with both colors: Engine A never loses, and
//     every game ends by the rules.
#[test]
fn engine_a_never_loses_to_the_random_engine() {
    let depth_two = SearchLimits {
        depth: Some(2),
        nodes: None,
        time: None,
    };
    for seed in 1..=2 {
        let mut engine_a = AbEngine::new();
        let mut random = RandomEngine::new(seed);
        let record = play_any(
            &mut engine_a,
            depth_two,
            &mut random,
            ANY_LIMITS,
            &from_start(),
        );
        assert_eq!(record.white(), "AB");
        assert_eq!(record.black(), "Random");
        assert_ended_by_the_rules(&record, &format!("Engine A as White, game {seed}"));
        assert_ne!(
            record.result(),
            GameResult::BlackWins,
            "Engine A lost as White, game {seed}"
        );
    }
    for seed in 1..=2 {
        let mut random = RandomEngine::new(seed);
        let mut engine_a = AbEngine::new();
        let record = play_any(
            &mut random,
            ANY_LIMITS,
            &mut engine_a,
            depth_two,
            &from_start(),
        );
        assert_eq!(record.white(), "Random");
        assert_eq!(record.black(), "AB");
        assert_ended_by_the_rules(&record, &format!("Engine A as Black, game {seed}"));
        assert_ne!(
            record.result(),
            GameResult::WhiteWins,
            "Engine A lost as Black, game {seed}"
        );
    }
}
