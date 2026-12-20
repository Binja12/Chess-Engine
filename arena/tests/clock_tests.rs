//! # The arena keeps the clock (arena, Jira B1: time in the game loop)
//!
//! **What is tested.** `play_game(white, black, opening, time_control, store)` with a time control.
//! - a side that uses more than it has left (plus the margin) loses by `Reason::Timeout`: White,
//!   Black, on the first move, on a later move, with no time at all;
//! - the time is checked before the answer is looked at: a late mate, a late illegal move and a
//!   late "no move" are all a time-out, and the late move is not in the record;
//! - a move in time is played, and then the mover gets its increment; the increment does not
//!   save the move that was late itself;
//! - the margin: a little over the time loses with margin zero and survives with a large margin,
//!   and far over the margin still loses;
//! - time used by one side never comes off the other side's clock;
//! - the clock a player is told on every ask: what both sides have left and both increments;
//! - the opening's moves cost no time and give no increment;
//! - a game without a time control: no clock is told and nobody loses on time;
//! - a time-out is a plain loss (also against a bare king), it is saved once like any game, and
//!   nobody is asked after it.
//!
//! **How a game is checked.** The scripted players of this file wait a given time before each
//! answer and keep the clock they were told on every ask. `play` runs a game with them and checks
//! what holds for every game: the names and the opening in the record, saved once, `new_game`
//! once per player, and one ask per move plus the one that lost the game. A player whose script
//! ran out answers with no move, so a game that goes on too long ends by `Reason::NoMove` and
//! the test's own check of the reason fails.
//!
//! **Real time.** These tests sleep. "Late" is always far over the clock and "in time" far under,
//! and the checks of what is left allow `SLACK` for a sleep that took longer than asked.
//!
//! Run only these tests with `cargo test -p arena --test clock_tests`.

use std::collections::VecDeque;
use std::thread::sleep;
use std::time::Duration;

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

/// White mates with `Ra8#` (a1a8): the black king is shut in by its own pawns.
const WHITE_MATES_IN_ONE: &str = "6k1/5ppp/8/8/8/8/8/R3K3 w - - 0 1";

/// Black to move mates with `Ra1#` (a8a1): the white king is shut in by its own pawns.
const BLACK_MATES_IN_ONE: &str = "r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1";

/// White has a rook and Black only its king: Black can never mate.
const BLACK_HAS_ONLY_A_KING: &str = "4k3/8/8/8/8/8/8/R3K3 w - - 0 1";

/// A clock that a late player overruns by far.
const SHORT: Duration = Duration::from_millis(30);

/// How long a late player waits: far over `SHORT`.
const LATE: Duration = Duration::from_millis(150);

/// A clock nobody runs out of in these tests.
const PLENTY: Duration = Duration::from_secs(10);

/// How much longer than asked a sleep (and the call around it) may take on a busy machine.
const SLACK: Duration = Duration::from_millis(500);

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

/// The moves of `record` without their times, in the order they were played.
fn played(record: &GameRecord) -> Vec<Move> {
    record.moves().iter().map(|played| played.mv).collect()
}

/// A move that is not legal in the start position: a white pawn from e2 to e5.
fn not_legal_for_white() -> Move {
    Move::new(square("e2"), square("e5"), QUIET)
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
    /// How many times `new_game` was called.
    new_games: usize,
}

impl Scripted {
    /// The player called `name` that plays `steps` in order.
    fn new(name: &str, steps: Vec<Step>) -> Scripted {
        Scripted {
            name: name.to_string(),
            script: steps.into(),
            asks: Vec::new(),
            new_games: 0,
        }
    }

    /// The player called `name` that plays the legal moves `moves` (UCI text) at once, in order.
    fn plays(name: &str, moves: &[&'static str]) -> Scripted {
        Scripted::new(name, moves.iter().map(|&text| at_once(text)).collect())
    }

    /// The clock it was told on ask number `place` (from 0). Panics when it was not asked that
    /// often, or was told no clock: in a timed game every ask tells the clock.
    fn told(&self, place: usize) -> Clock {
        let ask = self
            .asks
            .get(place)
            .unwrap_or_else(|| panic!("{} was asked only {} times", self.name, self.asks.len()));
        ask.unwrap_or_else(|| panic!("{} was told no clock on ask {place}", self.name))
    }
}

impl Player for Scripted {
    fn name(&self) -> &str {
        &self.name
    }

    /// Counts the call.
    fn new_game(&mut self) {
        self.new_games += 1;
    }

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

/// Checks that two records are the same game: `GameRecord` has no `==` of its own.
fn assert_same_record(one: &GameRecord, other: &GameRecord) {
    assert_eq!(one.white(), other.white());
    assert_eq!(one.black(), other.black());
    assert_eq!(one.opening(), other.opening());
    assert_eq!(one.moves(), other.moves());
    assert_eq!(one.result(), other.result());
    assert_eq!(one.reason(), other.reason());
}

/// Plays one game between two scripted players and checks what holds for every game:
/// - the record has the players' names and the opening;
/// - it was saved exactly once, and the saved record is the returned one;
/// - `new_game` was called once on each player;
/// - one ask per move of the record, plus the one that lost the game when it ended by a time-out,
///   an illegal move or no move, and none after the end.
fn play(
    white: &mut Scripted,
    black: &mut Scripted,
    opening: &Opening,
    time_control: Option<TimeControl>,
) -> GameRecord {
    let mut store = MemoryStore::default();
    let record = play_game(white, black, opening, time_control, &mut store)
        .expect("the game must end with a record");
    assert_eq!(record.white(), white.name);
    assert_eq!(record.black(), black.name);
    assert_eq!(record.opening(), opening);
    assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
    assert_same_record(&store.saved[0], &record);
    assert_eq!(white.new_games, 1, "new_game once for White");
    assert_eq!(black.new_games, 1, "new_game once for Black");

    let lost_on_its_ask = matches!(
        record.reason(),
        Reason::Timeout | Reason::IllegalMove | Reason::NoMove
    );
    assert_eq!(
        white.asks.len() + black.asks.len(),
        record.moves().len() + lost_on_its_ask as usize,
        "one ask per move, and none after the game ended ({:?})",
        record.reason()
    );
    record
}

/// Checks that `left` is `expected`, or less by at most `SLACK`: the player cannot have used
/// less time than it slept, and may have used a little more.
fn assert_left_about(left: Duration, expected: Duration, what: &str) {
    assert!(
        left <= expected,
        "{what}: {left:?} left, at most {expected:?} expected"
    );
    assert!(
        left + SLACK >= expected,
        "{what}: {left:?} left, about {expected:?} expected"
    );
}

// ---------- running out of time ----------

// 1. White answers long after its clock ran out: Black wins by time-out, White's move is not in
//    the record, and Black is never asked.
#[test]
fn white_runs_out_of_time_and_black_wins() {
    let mut white = Scripted::new(IVORY, vec![slow(LATE, "e2e4")]);
    let mut black = Scripted::plays(EBONY, &["e7e5"]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(SHORT), side(PLENTY))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert!(record.moves().is_empty(), "{:?}", texts(&played(&record)));
    assert!(black.asks.is_empty(), "Black must not be asked");
}

// 2. Black answers long after its clock ran out: White wins by time-out, and the record holds
//    the move played before, without the late one.
#[test]
fn black_runs_out_of_time_and_white_wins() {
    let mut white = Scripted::plays(IVORY, &["e2e4", "d2d4"]);
    let mut black = Scripted::new(EBONY, vec![slow(LATE, "e7e5")]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(PLENTY), side(SHORT))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(texts(&played(&record)), ["e2e4"]);
    assert_eq!(white.asks.len(), 1, "White must not be asked again");
}

// 3. The clock is for the whole game: White has 250 ms and uses 100 ms per move, so its first
//    move is in time and it runs out on its second or third. The moves before are in the record.
#[test]
fn the_time_of_every_move_adds_up_until_the_clock_runs_out() {
    let mut white = Scripted::new(
        IVORY,
        vec![
            slow(ms(100), "e2e4"),
            slow(ms(100), "g1f3"),
            slow(ms(100), "f1c4"),
        ],
    );
    let mut black = Scripted::plays(EBONY, &["e7e5", "b8c6", "g8f6"]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(ms(250)), side(PLENTY))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    let count = record.moves().len();
    assert!(
        count == 2 || count == 4,
        "White must run out on its second or third move: {:?}",
        texts(&played(&record))
    );
}

// 4. A side with no time at all loses on its first move, and is told it has nothing left.
#[test]
fn a_side_that_starts_with_no_time_loses_on_its_first_move() {
    let mut white = Scripted::new(IVORY, vec![slow(ms(20), "e2e4")]);
    let mut black = Scripted::plays(EBONY, &["e7e5"]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(Duration::ZERO), side(PLENTY))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert!(record.moves().is_empty());
    assert_eq!(white.told(0).white_left, Duration::ZERO);
}

// 5. A move that arrives in time does not lose: both sides think 20 ms per move with half a
//    second on the clock, and the game ends on the board.
#[test]
fn a_move_that_arrives_in_time_does_not_lose() {
    let mut white = Scripted::new(IVORY, vec![slow(ms(20), "f2f3"), slow(ms(20), "g2g4")]);
    let mut black = Scripted::new(EBONY, vec![slow(ms(20), "e7e5"), slow(ms(20), "d8h4")]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(ms(500)), side(ms(500)))),
    );
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(texts(&played(&record)), FOOLS_MATE);
}

// 6. With generous clocks and nobody slow, a timed game ends by the board as usual.
#[test]
fn a_timed_game_ends_by_the_board_when_nobody_runs_out() {
    let mut white = Scripted::plays(IVORY, &["f2f3", "g2g4"]);
    let mut black = Scripted::plays(EBONY, &["e7e5", "d8h4"]);
    let record = play(&mut white, &mut black, &from_start(), Some(generous()));
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(texts(&played(&record)), FOOLS_MATE);
}

// ---------- the time is checked before the answer ----------

// 7. White's mating move arrives late: White loses on time, it is not a checkmate, and the move
//    is not in the record.
#[test]
fn a_late_mating_move_by_white_loses_on_time() {
    let mut white = Scripted::new(IVORY, vec![slow(LATE, "a1a8")]);
    let mut black = Scripted::plays(EBONY, &[]);
    let record = play(
        &mut white,
        &mut black,
        &opening(WHITE_MATES_IN_ONE, &[]),
        Some(control(side(SHORT), side(PLENTY))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert!(record.moves().is_empty(), "{:?}", texts(&played(&record)));
}

// 8. The same for Black, which is also the first to move here.
#[test]
fn a_late_mating_move_by_black_loses_on_time() {
    let mut white = Scripted::plays(IVORY, &[]);
    let mut black = Scripted::new(EBONY, vec![slow(LATE, "a8a1")]);
    let record = play(
        &mut white,
        &mut black,
        &opening(BLACK_MATES_IN_ONE, &[]),
        Some(control(side(PLENTY), side(SHORT))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert!(record.moves().is_empty(), "{:?}", texts(&played(&record)));
    assert!(white.asks.is_empty(), "White must not be asked");
}

// 9. A late answer that is an illegal move, or no move, is a time-out: the clock is checked
//    before the answer is looked at.
#[test]
fn a_late_illegal_move_and_a_late_no_move_lose_on_time() {
    for answer in [Answer::Raw(not_legal_for_white()), Answer::Nothing] {
        let mut white = Scripted::new(IVORY, vec![after(LATE, answer)]);
        let mut black = Scripted::plays(EBONY, &[]);
        let record = play(
            &mut white,
            &mut black,
            &from_start(),
            Some(control(side(SHORT), side(PLENTY))),
        );
        assert_eq!(record.reason(), Reason::Timeout, "{answer:?}");
        assert_eq!(record.result(), GameResult::BlackWins, "{answer:?}");
        assert!(record.moves().is_empty(), "{answer:?}");
    }
}

// 10. In a timed game an illegal move, or no move, that arrives in time still loses for what it
//     is, not on time.
#[test]
fn an_illegal_move_and_no_move_in_time_lose_as_in_an_untimed_game() {
    for (answer, reason) in [
        (Answer::Raw(not_legal_for_white()), Reason::IllegalMove),
        (Answer::Nothing, Reason::NoMove),
    ] {
        let mut white = Scripted::new(IVORY, vec![after(Duration::ZERO, answer)]);
        let mut black = Scripted::plays(EBONY, &[]);
        let record = play(&mut white, &mut black, &from_start(), Some(generous()));
        assert_eq!(record.reason(), reason);
        assert_eq!(record.result(), GameResult::BlackWins);
        assert!(record.moves().is_empty());
    }
}

// ---------- the increment ----------

/// The game of the increment tests: White has 150 ms, plays its first move at once and thinks
/// 250 ms about its second. Black plays one move and then gives none.
fn play_with_whites_increment(increment: Duration) -> GameRecord {
    let mut white = Scripted::new(IVORY, vec![at_once("e2e4"), slow(ms(250), "g1f3")]);
    let mut black = Scripted::new(
        EBONY,
        vec![at_once("e7e5"), after(Duration::ZERO, Answer::Nothing)],
    );
    let white_clock = SideTime {
        time: ms(150),
        increment,
    };
    play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(white_clock, side(PLENTY))),
    )
}

// 11. Without an increment White's second move is late: 250 ms used with 150 ms left.
#[test]
fn without_an_increment_the_slow_second_move_loses_on_time() {
    let record = play_with_whites_increment(Duration::ZERO);
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(texts(&played(&record)), ["e2e4", "e7e5"]);
}

// 12. The same game with 400 ms added after each of White's moves: the second move is in time,
//     and the game goes on until Black gives no move.
#[test]
fn the_increment_of_the_first_move_saves_the_slow_second_move() {
    let record = play_with_whites_increment(ms(400));
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(texts(&played(&record)), ["e2e4", "e7e5", "g1f3"]);
}

// 13. The increment comes after a move that was in time: it does not save the move that was
//     late itself, however large it is.
#[test]
fn the_increment_does_not_save_the_move_that_was_late() {
    let mut white = Scripted::new(IVORY, vec![slow(LATE, "e2e4")]);
    let mut black = Scripted::plays(EBONY, &["e7e5"]);
    let white_clock = SideTime {
        time: SHORT,
        increment: PLENTY,
    };
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(white_clock, side(PLENTY))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert!(record.moves().is_empty());
}

// ---------- the margin ----------

/// The game of the margin tests: White has 50 ms and answers after 150 ms, about 100 ms over.
/// Black then gives no move.
fn play_with_margin(margin: Duration) -> GameRecord {
    let mut white = Scripted::new(IVORY, vec![slow(ms(150), "e2e4")]);
    let mut black = Scripted::new(EBONY, vec![after(Duration::ZERO, Answer::Nothing)]);
    let time_control = TimeControl {
        white: side(ms(50)),
        black: side(PLENTY),
        margin,
    };
    play(&mut white, &mut black, &from_start(), Some(time_control))
}

// 14. With margin zero, a little over the time is a loss.
#[test]
fn a_little_over_the_time_loses_with_margin_zero() {
    let record = play_with_margin(Duration::ZERO);
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert!(record.moves().is_empty());
}

// 15. With a margin far larger than the overshoot the move counts, and the game goes on.
#[test]
fn a_little_over_the_time_survives_with_a_large_margin() {
    let record = play_with_margin(ms(600));
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(record.result(), GameResult::WhiteWins);
    assert_eq!(texts(&played(&record)), ["e2e4"]);
}

// 16. The margin is a limit too: far over the time plus the margin still loses.
#[test]
fn far_over_the_time_plus_the_margin_still_loses() {
    let mut white = Scripted::new(IVORY, vec![slow(LATE, "e2e4")]);
    let mut black = Scripted::plays(EBONY, &["e7e5"]);
    let time_control = TimeControl {
        white: side(ms(20)),
        black: side(PLENTY),
        margin: ms(20),
    };
    let record = play(&mut white, &mut black, &from_start(), Some(time_control));
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
}

// ---------- each side has its own clock ----------

// 17. A slow White and a fast Black: Black is told its full time, exactly, before its first
//     move, and after it only what Black used itself is gone, not White's 200 ms.
#[test]
fn the_time_white_uses_does_not_come_off_blacks_clock() {
    let black_time = Duration::from_secs(5);
    let mut white = Scripted::new(IVORY, vec![slow(ms(200), "e2e4"), slow(ms(200), "g1f3")]);
    let mut black = Scripted::plays(EBONY, &["e7e5", "b8c6"]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(PLENTY), side(black_time))),
    );
    // White's script ends after two moves, so its third ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);

    assert_eq!(black.told(0).black_left, black_time);
    let later = black.told(1).black_left;
    assert!(later <= black_time, "{later:?}");
    assert!(
        later + ms(100) >= black_time,
        "Black played at once and was told {later:?} of {black_time:?}"
    );
    // and White's own time did go down
    assert!(black.told(0).white_left <= PLENTY - ms(200));
}

// 18. The other way round: a slow Black does not cost White anything.
#[test]
fn the_time_black_uses_does_not_come_off_whites_clock() {
    let black_time = Duration::from_secs(5);
    let mut white = Scripted::plays(IVORY, &["e2e4", "g1f3"]);
    let mut black = Scripted::new(EBONY, vec![slow(ms(200), "e7e5"), slow(ms(200), "b8c6")]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(side(PLENTY), side(black_time))),
    );
    assert_eq!(record.reason(), Reason::NoMove);

    assert_eq!(white.told(0).white_left, PLENTY);
    for place in [1, 2] {
        let left = white.told(place).white_left;
        assert!(left <= PLENTY, "ask {place}: {left:?}");
        assert!(
            left + ms(100) >= PLENTY,
            "ask {place}: White played at once and was told {left:?} of {PLENTY:?}"
        );
    }
    assert!(white.told(1).black_left <= black_time - ms(200));
}

// ---------- what the players are told ----------

// 19. The clock on every ask, with different times and increments for the two sides. White has
//     10 s + 1 s and thinks 100 ms, Black has 5 s + 2 s and thinks 50 ms.
//     - every ask tells both increments;
//     - the first ask tells the exact starting times, and Black's first ask its own exact time;
//     - after a move, the mover's time is down by what it used and up by its increment;
//     - a side's time does not change while the other side thinks.
#[test]
fn the_players_are_told_what_both_sides_have_left_and_both_increments() {
    let white_clock = SideTime {
        time: Duration::from_secs(10),
        increment: Duration::from_secs(1),
    };
    let black_clock = SideTime {
        time: Duration::from_secs(5),
        increment: Duration::from_secs(2),
    };
    let mut white = Scripted::new(IVORY, vec![slow(ms(100), "e2e4"), slow(ms(100), "g1f3")]);
    let mut black = Scripted::new(EBONY, vec![slow(ms(50), "e7e5"), slow(ms(50), "b8c6")]);
    let record = play(
        &mut white,
        &mut black,
        &from_start(),
        Some(control(white_clock, black_clock)),
    );
    // White's script ends after two moves, so its third ask gives no move
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(&played(&record)), ["e2e4", "e7e5", "g1f3", "b8c6"]);
    assert_eq!(white.asks.len(), 3);
    assert_eq!(black.asks.len(), 2);

    // the asks in the order of the game
    let asks = [
        white.told(0),
        black.told(0),
        white.told(1),
        black.told(1),
        white.told(2),
    ];
    for (place, clock) in asks.iter().enumerate() {
        assert_eq!(
            clock.white_increment, white_clock.increment,
            "ask {place}: White's increment"
        );
        assert_eq!(
            clock.black_increment, black_clock.increment,
            "ask {place}: Black's increment"
        );
    }

    // before anybody moved
    assert_eq!(asks[0].white_left, white_clock.time);
    assert_eq!(asks[0].black_left, black_clock.time);

    // after White's first move: 10 s - 100 ms + 1 s, and Black untouched
    assert_left_about(asks[1].white_left, ms(10_900), "White after its first move");
    assert_eq!(asks[1].black_left, black_clock.time);

    // after Black's first move: 5 s - 50 ms + 2 s, and White as it was
    assert_eq!(asks[2].white_left, asks[1].white_left);
    assert_left_about(asks[2].black_left, ms(6_950), "Black after its first move");

    // after White's second move: down 100 ms and up 1 s again
    assert_left_about(
        asks[3].white_left,
        asks[2].white_left + ms(900),
        "White after its second move",
    );
    assert_eq!(asks[3].black_left, asks[2].black_left);

    // after Black's second move: down 50 ms and up 2 s again
    assert_eq!(asks[4].white_left, asks[3].white_left);
    assert_left_about(
        asks[4].black_left,
        asks[3].black_left + ms(1_950),
        "Black after its second move",
    );
}

// 20. The opening's moves cost no time and give no increment: after an opening of three moves
//     the first ask (to Black) tells the exact starting times.
#[test]
fn the_openings_moves_cost_no_time() {
    let white_clock = SideTime {
        time: Duration::from_secs(10),
        increment: Duration::from_secs(1),
    };
    let black_clock = SideTime {
        time: Duration::from_secs(5),
        increment: Duration::from_secs(2),
    };
    let opening = opening(START_FEN, &["e2e4", "e7e5", "g1f3"]);
    let mut white = Scripted::plays(IVORY, &[]);
    let mut black = Scripted::plays(EBONY, &["b8c6"]);
    let record = play(
        &mut white,
        &mut black,
        &opening,
        Some(control(white_clock, black_clock)),
    );
    assert_eq!(record.reason(), Reason::NoMove);
    assert_eq!(texts(&played(&record)), ["b8c6"]);

    let first = black.told(0);
    assert_eq!(first.white_left, white_clock.time);
    assert_eq!(first.black_left, black_clock.time);
    assert_eq!(first.white_increment, white_clock.increment);
    assert_eq!(first.black_increment, black_clock.increment);
    // White's first own ask: it has not moved yet, so its time is still exact
    assert_eq!(white.told(0).white_left, white_clock.time);
}

// ---------- a game without clocks ----------

// 21. Without a time control no ask tells a clock, and a slow player does not lose.
#[test]
fn an_untimed_game_tells_no_clock_and_nobody_loses_on_time() {
    let mut white = Scripted::new(IVORY, vec![slow(LATE, "f2f3"), at_once("g2g4")]);
    let mut black = Scripted::new(EBONY, vec![at_once("e7e5"), slow(LATE, "d8h4")]);
    let record = play(&mut white, &mut black, &from_start(), None);
    assert_eq!(record.reason(), Reason::Checkmate);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(texts(&played(&record)), FOOLS_MATE);
    assert_eq!(white.asks, [None, None]);
    assert_eq!(black.asks, [None, None]);
}

// ---------- a time-out is a game like any other ----------

// 22. A game lost on time is saved once, and the saved record is the returned one, with the
//     moves played before the time-out.
#[test]
fn a_game_lost_on_time_is_saved_once_and_is_the_returned_record() {
    let mut white = Scripted::plays(IVORY, &["e2e4", "g1f3"]);
    let mut black = Scripted::new(EBONY, vec![at_once("e7e5"), slow(LATE, "b8c6")]);
    let mut store = MemoryStore::default();
    let opening = from_start();
    let record = play_game(
        &mut white,
        &mut black,
        &opening,
        Some(control(side(PLENTY), side(SHORT))),
        &mut store,
    )
    .expect("a game lost on time ends with a record");

    assert_eq!(store.saved.len(), 1);
    let saved = &store.saved[0];
    assert_eq!(saved.white(), IVORY);
    assert_eq!(saved.black(), EBONY);
    assert_eq!(saved.opening(), &opening);
    assert_eq!(texts(&played(saved)), ["e2e4", "e7e5", "g1f3"]);
    assert_eq!(saved.result(), GameResult::WhiteWins);
    assert_eq!(saved.reason(), Reason::Timeout);
    assert_same_record(saved, &record);
}

// 23. A time-out is a plain loss, also when the other side has only its king and could never
//     mate: Black wins, it is not a draw.
#[test]
fn a_time_out_against_a_bare_king_is_a_loss_not_a_draw() {
    let mut white = Scripted::new(IVORY, vec![slow(LATE, "a1a2")]);
    let mut black = Scripted::plays(EBONY, &[]);
    let record = play(
        &mut white,
        &mut black,
        &opening(BLACK_HAS_ONLY_A_KING, &[]),
        Some(control(side(SHORT), side(PLENTY))),
    );
    assert_eq!(record.reason(), Reason::Timeout);
    assert_eq!(record.result(), GameResult::BlackWins);
    assert!(record.moves().is_empty());
}
