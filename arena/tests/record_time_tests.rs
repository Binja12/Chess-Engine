//! # The record keeps the time of every move (arena, Jira B1: the times in the game's record)
//!
//! **What is tested.** `GameRecord::time_control()` and `GameRecord::move_times()` of the record
//! `play_game(white, black, opening, time_control, store)` gives and saves.
//! - the time control of the record is the one the game was played with, and `None` for a game
//!   without clocks;
//! - one time per move of `moves()`, in the same order, in timed games and in games without
//!   clocks: the time from asking the player to its answer;
//! - each time is the mover's own: the other side's thinking is not in it, also when Black moves
//!   first;
//! - the answer that ended the game without being played (late, illegal, no move) has no time,
//!   and neither have the opening's moves;
//! - the time in the record is the value that came off the clock: the clocks every player was
//!   told can be rebuilt from the record, exactly;
//! - a move that was over its clock but inside the margin is in the record with all its time;
//! - the saved record has the same time control and times as the returned one.
//!
//! **How a game is checked.** The scripted players of this file wait a given time before each
//! answer and keep the clock they were told on every ask. `play` runs a game with them and checks
//! what holds for every game: the time control of the record, one time per move, the times add up
//! to no more than the game took, and the saved record has the same times. A player whose script
//! ran out answers with no move, so most games here end by `Reason::NoMove`.
//!
//! **Real time.** These tests sleep. A "slow" move waits at least 100 ms more than a "fast" one,
//! a time is never less than the wait (a sleep is never shorter than asked), and a fast move may
//! take up to `QUICK` on a busy machine.
//!
//! Run only these tests with `cargo test -p arena --test record_time_tests`.

use std::collections::VecDeque;
use std::thread::sleep;
use std::time::{Duration, Instant};

use arena::game::{Clock, Player, SideTime, TimeControl, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use board::movegen::legal_moves;
use board::moves::{Move, QUIET};
use board::position::{Position, START_FEN};
use board::square::square_from_name;

/// The name of the scripted player that plays White.
const IVORY: &str = "Ivory";

/// The name of the scripted player that plays Black.
const EBONY: &str = "Ebony";

/// Fool's mate, `1. f3 e5 2. g4 Qh4#`: the shortest game, Black wins.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// The start position with Black to move.
const BLACK_MOVES_FIRST: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b KQkq - 0 1";

/// A clock that a late player overruns by far.
const SHORT: Duration = Duration::from_millis(30);

/// How long a late player waits: far over `SHORT`.
const LATE: Duration = Duration::from_millis(150);

/// How long a slow player waits before a move that is in time.
const SLOW: Duration = Duration::from_millis(120);

/// A move played at once must take less than this: well below `SLOW`, with room for a busy
/// machine.
const QUICK: Duration = Duration::from_millis(100);

/// A clock nobody runs out of in these tests.
const PLENTY: Duration = Duration::from_secs(10);

// ---------- positions, moves and openings ----------

/// `n` milliseconds.
fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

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

/// The moves as UCI text (e.g. `e2e4`), to compare and for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// A move that is never legal for White while its a-pawn stands on a2: the pawn from a2 to a5.
fn not_legal_for_white() -> Move {
    Move::new(square("a2"), square("a5"), QUIET)
}

// ---------- the time controls ----------

/// A side's clock with `time` and no increment.
fn side(time: Duration) -> SideTime {
    SideTime {
        time,
        increment: Duration::ZERO,
    }
}

/// The time control with these two clocks and no margin.
fn control(white: SideTime, black: SideTime) -> TimeControl {
    TimeControl {
        white,
        black,
        margin: Duration::ZERO,
    }
}

/// The time control where both sides have `PLENTY`, no increment and no margin.
fn generous() -> TimeControl {
    control(side(PLENTY), side(PLENTY))
}

/// A time control where nobody runs out, with a different time and increment for each side and
/// no margin: White has 10 s + 1 s, Black has 5 s + 2 s.
fn uneven() -> TimeControl {
    let white = SideTime {
        time: Duration::from_secs(10),
        increment: Duration::from_secs(1),
    };
    let black = SideTime {
        time: Duration::from_secs(5),
        increment: Duration::from_secs(2),
    };
    control(white, black)
}

// ---------- the scripted player ----------

/// What a scripted player answers when it is asked once.
#[derive(Clone, Copy, Debug)]
enum Answer {
    /// The legal move with this UCI text.
    Play(&'static str),
    /// This move as it is, legal or not.
    Raw(Move),
    /// No move at all.
    Nothing,
}

/// One turn of a scripted player: how long it waits, and what it answers then.
#[derive(Clone, Copy, Debug)]
struct Step {
    wait: Duration,
    answer: Answer,
}

/// The step that plays the legal move `text` at once.
fn at_once(text: &'static str) -> Step {
    after(Duration::ZERO, Answer::Play(text))
}

/// The step that plays the legal move `text` after waiting `wait`.
fn slow(wait: Duration, text: &'static str) -> Step {
    after(wait, Answer::Play(text))
}

/// The step that gives `answer` after waiting `wait`.
fn after(wait: Duration, answer: Answer) -> Step {
    Step { wait, answer }
}

/// A player that answers from a fixed script, one step per ask, and keeps the clock it was told
/// on every ask. When its script has run out it answers with no move.
struct Scripted {
    name: String,
    /// The steps it still has to play, the next one first.
    script: VecDeque<Step>,
    /// The clock it was told on each ask, in order.
    asks: Vec<Option<Clock>>,
}

impl Scripted {
    /// The player called `name` that plays `steps` in order.
    fn new(name: &str, steps: Vec<Step>) -> Scripted {
        Scripted {
            name: name.to_string(),
            script: steps.into(),
            asks: Vec::new(),
        }
    }

    /// The player called `name` that plays the legal moves `moves` (UCI text) at once, in order.
    fn plays(name: &str, moves: &[&'static str]) -> Scripted {
        Scripted::new(name, moves.iter().map(|&text| at_once(text)).collect())
    }

    /// The clock it was told on ask number `place` (from 0). Panics when it was told no clock:
    /// in a timed game every ask tells the clock.
    fn told(&self, place: usize) -> Clock {
        self.asks[place].unwrap_or_else(|| panic!("{} was told no clock on ask {place}", self.name))
    }
}

impl Player for Scripted {
    fn name(&self) -> &str {
        &self.name
    }

    /// Nothing to do: a script does not care which game it is in.
    fn new_game(&mut self) {}

    /// Keeps the clock it was told, waits as the next step says and gives its answer.
    fn next_move(&mut self, pos: &Position, clock: Option<Clock>) -> Option<Move> {
        self.asks.push(clock);
        let step = self.script.pop_front()?;
        sleep(step.wait);
        match step.answer {
            Answer::Play(text) => Some(legal(pos, text)),
            Answer::Raw(mv) => Some(mv),
            Answer::Nothing => None,
        }
    }
}

// ---------- the store, and playing a game ----------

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

/// Plays one game between two scripted players and checks what holds for the times of every
/// game:
/// - the record's time control is the one the game was played with;
/// - one time per move of the record;
/// - the times add up to no more than the whole game took;
/// - the game was saved once, with the same moves, time control and times as the returned record.
fn play(
    white: &mut Scripted,
    black: &mut Scripted,
    opening: &Opening,
    time_control: Option<TimeControl>,
) -> GameRecord {
    let mut store = MemoryStore::default();
    let started = Instant::now();
    let record = play_game(white, black, opening, time_control, &mut store)
        .expect("the game must end with a record");
    let took = started.elapsed();

    assert_eq!(
        record.time_control(),
        time_control,
        "the record's time control is the one the game was played with"
    );
    assert_eq!(
        record.move_times().len(),
        record.moves().len(),
        "one time per move: {:?} for {:?} ({:?})",
        record.move_times(),
        texts(record.moves()),
        record.reason()
    );
    let total: Duration = record.move_times().iter().sum();
    assert!(
        total <= took,
        "the moves took {total:?} together, but the whole game only {took:?}"
    );

    assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
    let saved = &store.saved[0];
    assert_eq!(saved.moves(), record.moves());
    assert_eq!(saved.time_control(), record.time_control());
    assert_eq!(saved.move_times(), record.move_times());
    record
}

/// Checks that the move at `place` took at least `wait`, the time its player slept, and less than
/// `wait + QUICK`.
fn assert_took_about(record: &GameRecord, place: usize, wait: Duration) {
    let times = record.move_times();
    let time = *times
        .get(place)
        .unwrap_or_else(|| panic!("move {place} has no time: {times:?}"));
    assert!(
        time >= wait,
        "move {place} took {time:?}, but its player waited {wait:?}: {times:?}"
    );
    assert!(
        time < wait + QUICK,
        "move {place} took {time:?}, far more than the {wait:?} its player waited: {times:?}"
    );
}

/// The clocks the two players were told, in the order of the game: `first` is the player that
/// was asked first. Panics on an ask that told no clock.
fn asks_in_order(first: &Scripted, second: &Scripted) -> Vec<Clock> {
    let mut asks = Vec::new();
    for place in 0..first.asks.len().max(second.asks.len()) {
        if place < first.asks.len() {
            asks.push(first.told(place));
        }
        if place < second.asks.len() {
            asks.push(second.told(place));
        }
    }
    asks
}

/// Checks that the clocks can be rebuilt from the record, exactly. Starting from the time
/// control, every move takes its time off its mover's clock and adds the mover's increment, and
/// what that gives must be what every ask of `asks` (in the order of the game) told about both
/// sides. `white_first` says which side made the first move of the record.
fn assert_clocks_rebuilt(record: &GameRecord, asks: &[Clock], white_first: bool) {
    let control = record
        .time_control()
        .expect("a timed game's record has its time control");
    let times = record.move_times();
    let mut white_left = control.white.time;
    let mut black_left = control.black.time;
    for (place, clock) in asks.iter().enumerate() {
        assert_eq!(
            clock.white_left, white_left,
            "ask {place}: White's clock rebuilt from {times:?}"
        );
        assert_eq!(
            clock.black_left, black_left,
            "ask {place}: Black's clock rebuilt from {times:?}"
        );
        // the last ask may be the one that ended the game: no move, so no time
        let Some(&used) = times.get(place) else {
            continue;
        };
        let white_moved = (place % 2 == 0) == white_first;
        if white_moved {
            white_left = white_left - used + control.white.increment;
        } else {
            black_left = black_left - used + control.black.increment;
        }
    }
}

// ---------- the time control of the record ----------

// 1. A timed game: the record gives back the whole time control, with each side's own time and
//    increment and the margin.
#[test]
fn the_record_of_a_timed_game_has_the_time_control_it_was_played_with() {
    let time_control = TimeControl {
        white: SideTime {
            time: Duration::from_secs(10),
            increment: ms(700),
        },
        black: SideTime {
            time: Duration::from_secs(5),
            increment: ms(300),
        },
        margin: ms(40),
    };
    let mut white = Scripted::plays(IVORY, &["f2f3", "g2g4"]);
    let mut black = Scripted::plays(EBONY, &["e7e5", "d8h4"]);
    let record = play(&mut white, &mut black, &from_start(), Some(time_control));
    assert_eq!(record.reason(), Reason::Checkmate);

    let kept = record
        .time_control()
        .expect("a timed game's record has its time control");
    assert_eq!(kept, time_control);
    assert_eq!(kept.white.time, Duration::from_secs(10));
    assert_eq!(kept.white.increment, ms(700));
    assert_eq!(kept.black.time, Duration::from_secs(5));
    assert_eq!(kept.black.increment, ms(300));
    assert_eq!(kept.margin, ms(40));
}

// 2. A game without clocks: no time control in the record, and still one time per move.
#[test]
fn the_record_of_a_game_without_clocks_has_no_time_control_and_still_a_time_per_move() {
    let mut white = Scripted::plays(IVORY, &["f2f3", "g2g4"]);
    let mut black = Scripted::plays(EBONY, &["e7e5", "d8h4"]);
    let record = play(&mut white, &mut black, &from_start(), None);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(texts(record.moves()), FOOLS_MATE);
    assert_eq!(record.time_control(), None);
    assert_eq!(record.move_times().len(), 4, "{:?}", record.move_times());
}

// 3. A game without clocks is measured like a timed one: the slow moves are slow in the record
//    and the fast ones fast, and being slow loses nothing.
#[test]
fn the_times_of_a_game_without_clocks_are_measured_too() {
    let mut white = Scripted::new(IVORY, vec![slow(SLOW, "f2f3"), at_once("g2g4")]);
    let mut black = Scripted::new(EBONY, vec![at_once("e7e5"), slow(SLOW, "d8h4")]);
    let record = play(&mut white, &mut black, &from_start(), None);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_took_about(&record, 0, SLOW);
    assert_took_about(&record, 1, Duration::ZERO);
    assert_took_about(&record, 2, Duration::ZERO);
    assert_took_about(&record, 3, SLOW);
}

// 4. A game lost on time still has its time control in the record.
#[test]
fn the_record_of_a_game_lost_on_time_has_its_time_control() {
    let time_control = control(side(SHORT), side(PLENTY));
    let mut white = Scripted::new(IVORY, vec![slow(LATE, "e2e4")]);
    let mut black = Scripted::plays(EBONY, &[]);
    let record = play(&mut white, &mut black, &from_start(), Some(time_control));
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.time_control(), Some(time_control));
}

// ---------- one time per move, in order ----------

// 5. Every move has its own time, in the order of the moves: the players wait 0, 150, 0, 300,
//    0 and 0 ms, and each time is at least its wait and less than the next longer wait.
#[test]
fn every_move_has_its_own_time_in_the_order_of_the_moves() {
    let waits = [ms(0), ms(150), ms(0), ms(300), ms(0), ms(0)];
    let mut white = Scripted::new(
        IVORY,
        vec![
            slow(waits[0], "e2e4"),
            slow(waits[2], "g1f3"),
            slow(waits[4], "f1c4"),
        ],
    );
    let mut black = Scripted::new(
        EBONY,
        vec![
            slow(waits[1], "e7e5"),
            slow(waits[3], "b8c6"),
            slow(waits[5], "g8f6"),
        ],
    );
    let record = play(&mut white, &mut black, &from_start(), Some(generous()));
    // White's script ends after three moves, so its fourth ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(
        texts(record.moves()),
        ["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "g8f6"]
    );
    assert_eq!(record.move_times().len(), 6);
    for (place, wait) in waits.into_iter().enumerate() {
        assert_took_about(&record, place, wait);
    }
}

// ---------- each time is the mover's own ----------

// 6. A slow White and a fast Black: the slow times are at White's places (0 and 2) and the fast
//    ones at Black's. Black's times do not hold the time White thought before them.
#[test]
fn a_slow_white_and_a_fast_black_have_their_times_at_their_own_places() {
    let mut white = Scripted::new(IVORY, vec![slow(SLOW, "e2e4"), slow(SLOW, "g1f3")]);
    let mut black = Scripted::plays(EBONY, &["e7e5", "b8c6"]);
    let record = play(&mut white, &mut black, &from_start(), Some(generous()));
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(record.moves()), ["e2e4", "e7e5", "g1f3", "b8c6"]);
    assert_took_about(&record, 0, SLOW);
    assert_took_about(&record, 1, Duration::ZERO);
    assert_took_about(&record, 2, SLOW);
    assert_took_about(&record, 3, Duration::ZERO);
}

// 7. The other way round: a fast White and a slow Black.
#[test]
fn a_fast_white_and_a_slow_black_have_their_times_at_their_own_places() {
    let mut white = Scripted::plays(IVORY, &["e2e4", "g1f3"]);
    let mut black = Scripted::new(EBONY, vec![slow(SLOW, "e7e5"), slow(SLOW, "b8c6")]);
    let record = play(&mut white, &mut black, &from_start(), Some(generous()));
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(record.moves()), ["e2e4", "e7e5", "g1f3", "b8c6"]);
    assert_took_about(&record, 0, Duration::ZERO);
    assert_took_about(&record, 1, SLOW);
    assert_took_about(&record, 2, Duration::ZERO);
    assert_took_about(&record, 3, SLOW);
}

// 8. A position with Black to move: the first time of the record is Black's, the slow side here.
#[test]
fn when_black_moves_first_the_first_time_is_blacks() {
    let mut white = Scripted::plays(IVORY, &["e2e4"]);
    let mut black = Scripted::new(EBONY, vec![slow(SLOW, "e7e5"), slow(SLOW, "b8c6")]);
    let record = play(
        &mut white,
        &mut black,
        &opening(BLACK_MOVES_FIRST, &[]),
        Some(generous()),
    );
    // White's script ends after one move, so its second ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(record.moves()), ["e7e5", "e2e4", "b8c6"]);
    assert_took_about(&record, 0, SLOW);
    assert_took_about(&record, 1, Duration::ZERO);
    assert_took_about(&record, 2, SLOW);
}

// ---------- the opening's moves have no times ----------

// 9. After an opening of three moves the record has a time for each move the players made and
//    none for the opening's: the first time is Black's, who is slow here.
#[test]
fn the_openings_moves_have_no_times() {
    let opening = opening(START_FEN, &["e2e4", "e7e5", "g1f3"]);
    let mut white = Scripted::plays(IVORY, &["f1c4"]);
    let mut black = Scripted::new(EBONY, vec![slow(SLOW, "b8c6"), slow(SLOW, "g8f6")]);
    let record = play(&mut white, &mut black, &opening, Some(generous()));
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(record.moves()), ["b8c6", "f1c4", "g8f6"]);
    assert_eq!(record.move_times().len(), 3, "{:?}", record.move_times());
    assert_took_about(&record, 0, SLOW);
    assert_took_about(&record, 1, Duration::ZERO);
    assert_took_about(&record, 2, SLOW);
}

// 10. The same in a game without clocks.
#[test]
fn the_openings_moves_have_no_times_in_a_game_without_clocks() {
    let opening = opening(START_FEN, &["e2e4", "e7e5"]);
    let mut white = Scripted::plays(IVORY, &["g1f3"]);
    let mut black = Scripted::plays(EBONY, &["b8c6"]);
    let record = play(&mut white, &mut black, &opening, None);
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(record.moves()), ["g1f3", "b8c6"]);
    assert_eq!(record.move_times().len(), 2, "{:?}", record.move_times());
}

// ---------- the answer that ended the game has no time ----------

// 11. Black's second answer is late: the record has the three moves before it and their three
//     times, and the late answer's 150 ms are nowhere in them.
#[test]
fn the_late_answer_that_lost_the_game_has_no_time() {
    let mut white = Scripted::plays(IVORY, &["e2e4", "g1f3"]);
    let mut black = Scripted::new(EBONY, vec![at_once("e7e5"), slow(LATE, "b8c6")]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(PLENTY), side(SHORT))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(texts(record.moves()), ["e2e4", "e7e5", "g1f3"]);
    assert_eq!(record.move_times().len(), 3, "{:?}", record.move_times());
    for place in 0..3 {
        assert_took_about(&record, place, Duration::ZERO);
    }
}

// 12. An illegal move and no move that arrive in time end the game without being played: they
//     have no time either, with clocks and without. The slow move before them keeps its time.
#[test]
fn an_illegal_move_and_no_move_have_no_time() {
    for time_control in [Some(generous()), None] {
        for (answer, reason) in [
            (Answer::Raw(not_legal_for_white()), Reason::IllegalMove),
            (Answer::Nothing, Reason::NoMove),
        ] {
            let mut white = Scripted::new(IVORY, vec![at_once("e2e4"), after(ms(50), answer)]);
            let mut black = Scripted::new(EBONY, vec![slow(SLOW, "e7e5")]);
            let record = play(&mut white, &mut black, &from_start(), time_control);
            assert_eq!(record.reason(), reason);
            assert_eq!(record.result(), GameResult::BlackWins);
            assert_eq!(texts(record.moves()), ["e2e4", "e7e5"]);
            assert_eq!(
                record.move_times().len(),
                2,
                "{reason:?}: {:?}",
                record.move_times()
            );
            assert_took_about(&record, 0, Duration::ZERO);
            assert_took_about(&record, 1, SLOW);
        }
    }
}

// 13. A game that ends on its first ask has no moves and no times: a late answer, an illegal
//     move and no move.
#[test]
fn a_game_that_ends_before_any_move_is_played_has_no_times() {
    // White's clock is short only where it has to run out
    let endings = [
        (after(LATE, Answer::Play("e2e4")), SHORT, Reason::Timeout),
        (
            after(Duration::ZERO, Answer::Raw(not_legal_for_white())),
            PLENTY,
            Reason::IllegalMove,
        ),
        (
            after(Duration::ZERO, Answer::Nothing),
            PLENTY,
            Reason::NoMove,
        ),
    ];
    for (step, white_time, reason) in endings {
        let mut white = Scripted::new(IVORY, vec![step]);
        let mut black = Scripted::plays(EBONY, &[]);
        let record = play(
            &mut white,
            &mut black,
            &from_start(),
            Some(control(side(white_time), side(PLENTY))),
        );
        assert_eq!(record.reason(), reason);
        assert!(record.moves().is_empty(), "{reason:?}");
        assert!(
            record.move_times().is_empty(),
            "{reason:?}: {:?}",
            record.move_times()
        );
    }
}

// 14. The same in a game without clocks, and after an opening with moves: the record has no
//     times at all, not the opening's either.
#[test]
fn a_game_without_clocks_that_ends_on_its_first_ask_has_no_times() {
    let opening = opening(START_FEN, &["e2e4", "e7e5", "g1f3"]);
    let mut white = Scripted::plays(IVORY, &[]);
    let mut black = Scripted::new(EBONY, vec![after(ms(30), Answer::Nothing)]);
    let record = play(&mut white, &mut black, &opening, None);
    assert_eq!(record.reason(), Reason::NoMove);
    assert!(record.moves().is_empty());
    assert!(record.move_times().is_empty(), "{:?}", record.move_times());
}

// ---------- a game that ends by the board ----------

// 15. The move that ends the game on the board was played, so it has a time: Black thinks about
//     its mate, and that is the fourth time of the record.
#[test]
fn the_mating_move_has_a_time_too() {
    let mut white = Scripted::plays(IVORY, &["f2f3", "g2g4"]);
    let mut black = Scripted::new(EBONY, vec![at_once("e7e5"), slow(SLOW, "d8h4")]);
    let record = play(&mut white, &mut black, &from_start(), Some(generous()));
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(texts(record.moves()), FOOLS_MATE);
    assert_eq!(record.move_times().len(), 4, "{:?}", record.move_times());
    assert_took_about(&record, 3, SLOW);
}

// ---------- the margin ----------

// 16. White has 50 ms, answers after 150 ms and survives by a large margin: the move is in the
//     record with all the time it took, more than White's whole clock.
#[test]
fn a_move_over_its_clock_but_inside_the_margin_has_all_its_time() {
    let time_control = TimeControl {
        white: side(ms(50)),
        black: side(PLENTY),
        margin: ms(600),
    };
    let mut white = Scripted::new(IVORY, vec![slow(ms(150), "e2e4")]);
    let mut black = Scripted::plays(EBONY, &[]);
    let record = play(&mut white, &mut black, &from_start(), Some(time_control));
    // Black's script is empty, so its first ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(record.moves()), ["e2e4"]);
    assert_took_about(&record, 0, ms(150));
}

// ---------- the clocks can be rebuilt from the record ----------

// 17. The time in the record is the value that came off the clock. With different times and
//     increments for the two sides, every clock a player was told is exactly its starting time,
//     less the times of its moves so far, plus one increment per move: for both sides, on every
//     ask, the last one (which gave no move) included.
#[test]
fn the_clocks_every_player_was_told_can_be_rebuilt_from_the_record() {
    let mut white = Scripted::new(
        IVORY,
        vec![slow(ms(40), "e2e4"), at_once("g1f3"), slow(ms(70), "f1c4")],
    );
    let mut black = Scripted::new(
        EBONY,
        vec![slow(ms(20), "e7e5"), slow(ms(50), "b8c6"), at_once("g8f6")],
    );
    let record = play(&mut white, &mut black, &from_start(), Some(uneven()));
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(record.moves().len(), 6);
    assert_eq!(record.move_times().len(), 6, "{:?}", record.move_times());

    let asks = asks_in_order(&white, &black);
    assert_eq!(asks.len(), 7, "one ask per move and the one without a move");
    assert_clocks_rebuilt(&record, &asks, true);
}

// 18. The same when Black makes the first move of the record, after an opening of three moves:
//     the opening's moves take no time and give no increment, so the rebuilding starts from the
//     time control as it is.
#[test]
fn the_clocks_can_be_rebuilt_when_black_moves_first_after_an_opening() {
    let opening = opening(START_FEN, &["e2e4", "e7e5", "g1f3"]);
    let mut white = Scripted::new(IVORY, vec![slow(ms(30), "f1c4"), at_once("d2d3")]);
    let mut black = Scripted::new(EBONY, vec![slow(ms(60), "b8c6"), slow(ms(20), "g8f6")]);
    let record = play(&mut white, &mut black, &opening, Some(uneven()));
    // Black's script ends after two moves, so its third ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(record.moves()), ["b8c6", "f1c4", "g8f6", "d2d3"]);
    assert_eq!(record.move_times().len(), 4, "{:?}", record.move_times());

    let asks = asks_in_order(&black, &white);
    assert_eq!(asks.len(), 5, "one ask per move and the one without a move");
    assert_clocks_rebuilt(&record, &asks, false);
}

// 19. A game lost on time: the clocks told up to the late ask can be rebuilt from the moves
//     played before it, so the late answer took nothing off the record's clocks.
#[test]
fn the_clocks_of_a_game_lost_on_time_can_be_rebuilt_up_to_the_late_ask() {
    let time_control = TimeControl {
        white: SideTime {
            time: PLENTY,
            increment: ms(500),
        },
        black: SideTime {
            time: ms(60),
            increment: ms(10),
        },
        margin: Duration::ZERO,
    };
    let mut white = Scripted::new(IVORY, vec![slow(ms(40), "e2e4"), at_once("g1f3")]);
    let mut black = Scripted::new(EBONY, vec![at_once("e7e5"), slow(LATE, "b8c6")]);
    let record = play(&mut white, &mut black, &from_start(), Some(time_control));
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(texts(record.moves()), ["e2e4", "e7e5", "g1f3"]);
    assert_eq!(record.move_times().len(), 3, "{:?}", record.move_times());

    let asks = asks_in_order(&white, &black);
    assert_eq!(asks.len(), 4, "one ask per move and the late one");
    assert_clocks_rebuilt(&record, &asks, true);
}

// ---------- the saved record ----------

// 20. The record handed to the store has the same time control and the same times as the
//     returned one, and the times are the measured ones.
#[test]
fn the_saved_record_has_the_same_time_control_and_times_as_the_returned_one() {
    let time_control = TimeControl {
        margin: ms(25),
        ..uneven()
    };
    let mut white = Scripted::new(IVORY, vec![slow(SLOW, "f2f3"), at_once("g2g4")]);
    let mut black = Scripted::new(EBONY, vec![at_once("e7e5"), slow(ms(60), "d8h4")]);
    let mut store = MemoryStore::default();
    let record = play_game(
        &mut white,
        &mut black,
        &from_start(),
        Some(time_control),
        &mut store,
    )
    .expect("the game must end with a record");

    assert_eq!(store.saved.len(), 1);
    let saved = &store.saved[0];
    assert_eq!(saved.time_control(), Some(time_control));
    assert_eq!(saved.time_control(), record.time_control());
    assert_eq!(saved.move_times().len(), 4, "{:?}", saved.move_times());
    assert_eq!(saved.move_times(), record.move_times());
    assert!(saved.move_times()[0] >= SLOW, "{:?}", saved.move_times());
    // and the store gives the same back
    let kept = store.games().expect("the store gives its games");
    assert_eq!(kept[0].time_control(), record.time_control());
    assert_eq!(kept[0].move_times(), record.move_times());
}
