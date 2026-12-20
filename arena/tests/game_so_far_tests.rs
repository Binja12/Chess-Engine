//! # The players are told the game so far (arena, Jira B3: what the game loop hands a player)
//!
//! **What is tested.** What `play_game(white, black, opening, time_control, store)` gives a
//! player each time it asks for a move: `next_move(pos, start, moves, clock)`.
//! - `start` is the opening's start position, on every ask;
//! - `moves` is the opening's moves followed by every move played in the game so far, in order
//!   and as the same moves (their kind included);
//! - playing `moves` from `start` gives exactly `pos`, history included;
//! - this holds for both players, over several moves, for an opening without moves and for one
//!   with moves, from the normal start position and from a FEN, with White or Black asked first,
//!   in a game with clocks, and on the ask whose answer loses the game;
//! - a second game with the same players starts its list again;
//! - an engine player answers for the position alone, whatever start and moves come with it.
//!
//! **How a game is checked.** The scripted players of this file write everything they are given
//! on every ask to one shared log, so the order of the asks of both players is known. `play` runs
//! a game with them and `assert_told_the_game_so_far` checks every ask of the log against the
//! opening and the game's record. A player whose script ran out answers with no move, so most
//! games here end by `Reason::NoMove`.
//!
//! Run only these tests with `cargo test -p arena --test game_so_far_tests`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arena::game::{Clock, EnginePlayer, Player, SideTime, TimeControl, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use board::color::Color;
use board::movegen::legal_moves;
use board::moves::{CAPTURE, EN_PASSANT, KING_CASTLE, Move, QUEEN_CASTLE};
use board::position::{Position, START_FEN};
use engine_api::SearchLimits;
use engine_random::RandomEngine;

/// The name of the scripted player that plays White.
const IVORY: &str = "Ivory";

/// The name of the scripted player that plays Black.
const EBONY: &str = "Ebony";

/// Fool's mate, `1. f3 e5 2. g4 Qh4#`: the shortest game, Black wins.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// Scholar's mate, `1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6 4. Qxf7#`: White wins.
const SCHOLARS_MATE: [&str; 7] = ["e2e4", "e7e5", "d1h5", "b8c6", "f1c4", "g8f6", "h5f7"];

/// Both sides can castle to both sides, White to move.
const BOTH_CAN_CASTLE: &str = "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R w KQkq - 0 1";

/// Black to move: after `d7d5` the white pawn on e5 can take it en passant (e5d6).
const BEFORE_BLACKS_DOUBLE_PUSH: &str = "4k3/3p4/8/4P3/8/8/8/4K3 b - - 0 1";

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
    record.moves().iter().map(|played| played.mv()).collect()
}

// ---------- the scripted player and its log ----------

/// Everything a player was given on one ask.
#[derive(Clone, Debug)]
struct Told {
    /// The name of the player that was asked.
    player: String,
    /// The position it was asked about.
    pos: Position,
    /// The start position it was told.
    start: Position,
    /// The moves it was told.
    moves: Vec<Move>,
    /// The clock it was told.
    clock: Option<Clock>,
}

/// Every ask of a test, in order. Shared by both players of a game, so it also tells which of
/// the two was asked when.
type Log = Arc<Mutex<Vec<Told>>>;

/// A new, empty log.
fn new_log() -> Log {
    Arc::new(Mutex::new(Vec::new()))
}

/// The asks of `log` from place `from` on.
fn asks_since(log: &Log, from: usize) -> Vec<Told> {
    log.lock().expect("the log is not poisoned")[from..].to_vec()
}

/// A player that plays the legal moves of a fixed script, one per ask, and writes everything it
/// is given on every ask to the log. When its script has run out it answers with no move.
struct Scripted {
    name: String,
    /// The moves it still has to play (UCI text), the next one first.
    script: VecDeque<&'static str>,
    log: Log,
}

impl Scripted {
    /// The player called `name` that plays `moves` (UCI text) in order and writes to `log`.
    fn plays(name: &str, log: &Log, moves: &[&'static str]) -> Scripted {
        Scripted {
            name: name.to_string(),
            script: moves.iter().copied().collect(),
            log: Arc::clone(log),
        }
    }

    /// Gives the player a new script, for its next game.
    fn rescript(&mut self, moves: &[&'static str]) {
        self.script = moves.iter().copied().collect();
    }
}

impl Player for Scripted {
    fn name(&self) -> &str {
        &self.name
    }

    /// Nothing to forget: the script goes on.
    fn new_game(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// Writes what it is given to the log and plays the next move of its script.
    fn next_move(
        &mut self,
        pos: &Position,
        start: &Position,
        moves: &[Move],
        clock: Option<Clock>,
    ) -> Option<Move> {
        self.log
            .lock()
            .expect("the log is not poisoned")
            .push(Told {
                player: self.name.clone(),
                pos: pos.clone(),
                start: start.clone(),
                moves: moves.to_vec(),
                clock,
            });
        let text = self.script.pop_front()?;
        Some(legal(pos, text))
    }
}

/// The two scripted players that play `line` (UCI text) from a position with `first` to move:
/// White as `IVORY`, Black as `EBONY`, each with its own moves of the line.
fn players_for(line: &[&'static str], first: Color, log: &Log) -> (Scripted, Scripted) {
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

// ---------- the store, and playing and checking a game ----------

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

/// Plays one game between two scripted players that write to `log`, checks every ask of this
/// game (`assert_told_the_game_so_far`), and gives the record and the asks of this game.
fn play(
    white: &mut Scripted,
    black: &mut Scripted,
    opening: &Opening,
    time_control: Option<TimeControl>,
    log: &Log,
) -> (GameRecord, Vec<Told>) {
    // a log can hold several games: only the asks of this one are checked
    let before = log.lock().expect("the log is not poisoned").len();
    let mut store = MemoryStore::default();
    let record = play_game(white, black, opening, time_control, &mut store)
        .expect("the game must end with a record");
    assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
    let told = asks_since(log, before);
    assert_told_the_game_so_far(&told, opening, &record);
    (record, told)
}

/// Checks every ask of the game of `record`, played from `opening`:
/// - one ask per move of the record, plus the one whose answer lost the game when it ended that
///   way;
/// - the ask went to the player of the side to move;
/// - `start` is the opening's start position;
/// - `moves` is the opening's moves followed by the moves played before this ask;
/// - playing `moves` from `start` gives exactly `pos`.
fn assert_told_the_game_so_far(told: &[Told], opening: &Opening, record: &GameRecord) {
    let lost_by_its_answer = matches!(
        record.reason(),
        Reason::IllegalMove | Reason::NoMove | Reason::Timeout
    );
    let played = played(record);
    assert_eq!(
        told.len(),
        played.len() + lost_by_its_answer as usize,
        "one ask per move, and none after the game ended ({:?})",
        record.reason()
    );
    for (place, ask) in told.iter().enumerate() {
        let mut so_far = opening.moves().to_vec();
        so_far.extend_from_slice(&played[..place]);

        let to_move = match ask.pos.side_to_move() {
            Color::White => record.white(),
            Color::Black => record.black(),
        };
        assert_eq!(ask.player, to_move, "ask {place} went to the wrong player");
        assert_eq!(&ask.start, opening.start(), "ask {place}: the start");
        assert_eq!(
            texts(&ask.moves),
            texts(&so_far),
            "ask {place}: the moves so far"
        );
        assert_eq!(ask.moves, so_far, "ask {place}: the kind of each move");
        // `==` on positions compares the history too
        assert_eq!(
            position_after(&ask.start, &ask.moves),
            ask.pos,
            "ask {place}: playing the moves from the start must give the position"
        );
    }
}

// ---------- an opening without moves ----------

// 1. From the start position, without opening moves: the first ask is told no move, the second
//    the one move played, and every ask of both players the whole game so far, up to the mate.
#[test]
fn from_the_start_position_every_ask_is_told_all_moves_played_so_far() {
    let log = new_log();
    let opening = from_start();
    let (mut white, mut black) = players_for(&SCHOLARS_MATE, Color::White, &log);
    let (record, told) = play(&mut white, &mut black, &opening, None, &log);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(told.len(), 7);

    assert!(told[0].moves.is_empty(), "{:?}", texts(&told[0].moves));
    assert_eq!(texts(&told[1].moves), ["e2e4"]);
    assert_eq!(texts(&told[2].moves), ["e2e4", "e7e5"]);
    assert_eq!(texts(&told[6].moves), SCHOLARS_MATE[..6]);
    for ask in &told {
        assert_eq!(ask.start.to_fen(), START_FEN);
    }
    // four asks to White and three to Black, each with a list as long as the game was then
    let lengths = |name: &str| -> Vec<usize> {
        told.iter()
            .filter(|ask| ask.player == name)
            .map(|ask| ask.moves.len())
            .collect()
    };
    assert_eq!(lengths(IVORY), [0, 2, 4, 6]);
    assert_eq!(lengths(EBONY), [1, 3, 5]);
}

// 2. From a FEN without opening moves, Black asked first: the start is that FEN's position, and
//    the first ask is told no move.
#[test]
fn from_a_fen_without_moves_the_start_is_that_position() {
    let log = new_log();
    let opening = opening(BEFORE_BLACKS_DOUBLE_PUSH, &[]);
    let mut white = Scripted::plays(IVORY, &log, &["e5d6"]);
    let mut black = Scripted::plays(EBONY, &log, &["d7d5", "e8d7"]);
    let (record, told) = play(&mut white, &mut black, &opening, None, &log);
    // White's script ends after one move, so its second ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(told.len(), 4);

    assert_eq!(told[0].player, EBONY);
    assert!(told[0].moves.is_empty(), "{:?}", texts(&told[0].moves));
    for ask in &told {
        assert_eq!(ask.start.to_fen(), BEFORE_BLACKS_DOUBLE_PUSH);
    }
    assert_eq!(texts(&told[3].moves), ["d7d5", "e5d6", "e8d7"]);
    // the en passant capture is told as the move it was
    assert_eq!(told[3].moves[1].flag(), EN_PASSANT);
}

// ---------- an opening with moves ----------

// 3. After an opening with moves the first ask is told exactly the opening's moves, and every
//    later ask the opening's moves followed by the moves played. Here Black is asked first.
#[test]
fn after_an_opening_the_list_starts_with_the_openings_moves() {
    let log = new_log();
    let opening = opening(START_FEN, &["e2e4", "e7e5", "g1f3"]);
    let mut white = Scripted::plays(IVORY, &log, &["f1c4"]);
    let mut black = Scripted::plays(EBONY, &log, &["b8c6", "g8f6"]);
    let (record, told) = play(&mut white, &mut black, &opening, None, &log);
    // White's script ends after one move, so its second ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(told.len(), 4);

    assert_eq!(told[0].player, EBONY);
    assert_eq!(told[0].moves, opening.moves());
    assert_eq!(texts(&told[1].moves), ["e2e4", "e7e5", "g1f3", "b8c6"]);
    assert_eq!(
        texts(&told[3].moves),
        ["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "g8f6"]
    );
    for ask in &told {
        assert_eq!(&ask.start, opening.start());
        assert_eq!(ask.start.to_fen(), START_FEN);
    }
}

// 4. An opening with moves from a FEN: the start is the FEN's position, not the position after
//    the opening, and the opening's castling moves and the game's capture are told as the moves
//    they were.
#[test]
fn after_an_opening_from_a_fen_the_start_is_the_fens_position() {
    let log = new_log();
    let opening = opening(BOTH_CAN_CASTLE, &["e1g1", "e8c8"]);
    let mut white = Scripted::plays(IVORY, &log, &["a2a4", "a4b5"]);
    let mut black = Scripted::plays(EBONY, &log, &["b7b5"]);
    let (record, told) = play(&mut white, &mut black, &opening, None, &log);
    // Black's script ends after one move, so its second ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(told.len(), 4);

    assert_eq!(told[0].player, IVORY);
    assert_eq!(told[0].moves, opening.moves());
    for ask in &told {
        assert_eq!(ask.start.to_fen(), BOTH_CAN_CASTLE);
    }
    let last = &told[3];
    assert_eq!(texts(&last.moves), ["e1g1", "e8c8", "a2a4", "b7b5", "a4b5"]);
    assert_eq!(last.moves[0].flag(), KING_CASTLE);
    assert_eq!(last.moves[1].flag(), QUEEN_CASTLE);
    assert_eq!(last.moves[4].flag(), CAPTURE);
}

// 5. A whole game after an opening, up to the mate: both players, every ask.
#[test]
fn a_whole_game_after_an_opening_is_told_move_by_move() {
    let log = new_log();
    let opening = opening(START_FEN, &FOOLS_MATE[..1]);
    let (mut white, mut black) = players_for(&FOOLS_MATE[1..], Color::Black, &log);
    let (record, told) = play(&mut white, &mut black, &opening, None, &log);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(told.len(), 3);
    assert_eq!(texts(&told[0].moves), ["f2f3"]);
    assert_eq!(texts(&told[1].moves), ["f2f3", "e7e5"]);
    assert_eq!(texts(&told[2].moves), ["f2f3", "e7e5", "g2g4"]);
}

// ---------- the same in other games ----------

// 6. The ask whose answer loses the game is told the game so far like any other: here the first
//    ask of the game, after an opening, gets no move.
#[test]
fn the_ask_that_loses_the_game_is_told_the_game_so_far() {
    let log = new_log();
    let opening = opening(START_FEN, &["e2e4", "e7e5"]);
    let mut white = Scripted::plays(IVORY, &log, &[]);
    let mut black = Scripted::plays(EBONY, &log, &[]);
    let (record, told) = play(&mut white, &mut black, &opening, None, &log);
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].player, IVORY);
    assert_eq!(told[0].moves, opening.moves());
    assert_eq!(&told[0].start, opening.start());
}

// 7. A game with clocks tells the same start and moves, next to the clock.
#[test]
fn a_game_with_clocks_is_told_the_same_start_and_moves() {
    let log = new_log();
    let opening = opening(START_FEN, &["e2e4"]);
    let (mut white, mut black) = players_for(&SCHOLARS_MATE[1..], Color::Black, &log);
    let side = SideTime::new(Duration::from_secs(10), Duration::from_secs(1));
    let time_control = TimeControl::new(side, side, Duration::ZERO);
    let (record, told) = play(&mut white, &mut black, &opening, Some(time_control), &log);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(told.len(), 6);
    for ask in &told {
        assert!(ask.clock.is_some(), "a game with clocks tells the clock");
    }
    assert_eq!(texts(&told[0].moves), ["e2e4"]);
    assert_eq!(texts(&told[5].moves), SCHOLARS_MATE[..6]);
}

// 8. A second game with the same players starts its list again: nothing of the first game is in
//    it, and its start is the second opening's.
#[test]
fn a_second_game_is_told_its_own_start_and_moves() {
    let log = new_log();
    let (mut white, mut black) = players_for(&FOOLS_MATE, Color::White, &log);
    let (first, _) = play(&mut white, &mut black, &from_start(), None, &log);
    assert_eq!(first.reason(), Reason::Checkmate);

    let second_opening = opening(BEFORE_BLACKS_DOUBLE_PUSH, &["d7d5"]);
    white.rescript(&["e5d6"]);
    black.rescript(&["e8d7"]);
    let (second, told) = play(&mut white, &mut black, &second_opening, None, &log);
    assert_eq!(second.reason(), Reason::NoMove);
    assert_eq!(told.len(), 3);
    assert_eq!(told[0].player, IVORY);
    assert_eq!(texts(&told[0].moves), ["d7d5"]);
    assert_eq!(texts(&told[2].moves), ["d7d5", "e5d6", "e8d7"]);
    for ask in &told {
        assert_eq!(ask.start.to_fen(), BEFORE_BLACKS_DOUBLE_PUSH);
    }
}

// ---------- an engine as a player ----------

// 9. An engine player answers for the position alone: told the whole game so far, or the
//    position as a start without moves, the same engine gives the same legal move.
#[test]
fn an_engine_player_answers_for_the_position_alone() {
    let limits = SearchLimits {
        depth: Some(1),
        nodes: None,
        time: None,
    };
    let start = position(START_FEN);
    let line = opening(START_FEN, &["e2e4", "e7e5", "g1f3"]);
    let pos = position_after(line.start(), line.moves());
    for seed in 1..=5 {
        let mut engine = RandomEngine::new(seed);
        let mut player = EnginePlayer::new(&mut engine, limits);
        let with_the_game = player.next_move(&pos, &start, line.moves(), None);

        let mut engine = RandomEngine::new(seed);
        let mut player = EnginePlayer::new(&mut engine, limits);
        let with_the_position = player.next_move(&pos, &pos, &[], None);

        let answer = with_the_game.expect("the engine must answer with a move");
        assert!(
            legal_moves(&mut pos.clone()).as_slice().contains(&answer),
            "seed {seed}: {answer} is not legal in {}",
            pos.to_fen()
        );
        assert_eq!(with_the_game, with_the_position, "seed {seed}");
    }
}
