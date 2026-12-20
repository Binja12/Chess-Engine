//! # A program that crashes, hangs or sends an illegal move loses the game (arena, Jira B3)
//!
//! **What is tested.** `UciPlayer::connect_within(name, options, limits, answers, commands,
//! ready_time)` and the `Player` it gives, talking to a scripted program in memory that is slow,
//! silent, gone, or wrong.
//! - before a game every answer has a set time, `ready_time`: no `uciok` in that time after
//!   `uci`, or no `readyok` in that time after `isready`, is an error with the engine's name, not
//!   before the time has passed and soon after it; each of the two waits has the whole time; lines
//!   that are not the awaited one do not stand in for it; an answer inside the time is accepted;
//!   `READY_TIME` is 15 seconds;
//! - `new_game()` is `Err` when `readyok` does not come in `ready_time` or the program's output
//!   has ended, and `Ok(())` otherwise;
//! - in a game, output that ends before `bestmove` is no move, noticed long before a clock runs
//!   out; through `play_game` that player loses by `Reason::NoMove`;
//! - with a clock, a program that does not say `bestmove` is waited for until the clock of the
//!   side to move is at zero, not shorter and not much longer, whatever the other clock and the
//!   increments are, and whatever else the program says in the meantime; through `play_game` that
//!   player loses by `Reason::Timeout`;
//! - a `bestmove` inside the time is the answer; without a clock a late answer is still the
//!   answer; `ready_time` is not a time for a move;
//! - a player that failed in a game (its output ended, or it did not answer in time) is gone:
//!   every later question gets no move at once, `new_game()` is `Err`, dropping it returns at
//!   once, and a second `play_game` with it is `GameError::NotReady` with its name and is not
//!   saved;
//! - a `bestmove` whose text is a move that is not legal in the position is given as a move with
//!   that text, which is not among the legal ones; through `play_game` that player loses by
//!   `Reason::IllegalMove`;
//! - text that is not a move at all, `(none)`, `0000` and a `bestmove` with nothing after it are
//!   no move; through `play_game` that player loses by `Reason::NoMove`;
//! - a legal move is still given as the legal move of the position;
//! - every game that was lost this way is saved like any game.
//!
//! **The scripted program.** `Program` stands in for the outside program. A test tells it what to
//! do when it gets a command (`uci`, `isready`, `ucinewgame`, `go`): say lines, each a set time
//! after the command arrived, say nothing, or end its output. Without that it says what a program
//! usually says to `uci` and `isready`, at once, and nothing to the rest. It behaves like a program
//! behind a pipe:
//! - it only gets a command once the command is flushed;
//! - while it runs and has nothing to say, whoever reads its output waits, on whatever thread;
//! - its output ends when a test says so, after `quit`, when its input is closed, when the test
//!   that made it is over, and by itself after `LIFETIME`: no reader is left waiting forever.
//!
//! **No test hangs.** Every test runs on another thread and fails when it is not done after
//! `LIMIT`. Times are checked from both sides: never earlier than the time that was set, and at
//! most `SOON` later.
//!
//! Run only these tests with `cargo test -p arena --test uci_player_failure_tests`.

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, Read, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use arena::engines::RegistryError;
use arena::game::{Clock, GameError, Player, SideTime, TimeControl, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use arena::uci_player::{READY_TIME, UciPlayer};
use board::color::Color;
use board::movegen::legal_moves;
use board::moves::{KING_CASTLE, Move, QUEEN_PROMOTION};
use board::position::{Position, START_FEN};
use engine_api::SearchLimits;

/// The name the tests give their player: not the name the scripted program calls itself.
const NAME: &str = "sparring";

/// How long a test may take before it fails instead of hanging.
const LIMIT: Duration = Duration::from_secs(20);

/// How long after its set time something may still happen, on a machine that is busy.
const SOON: Duration = Duration::from_secs(2);

/// The ready time of the tests in which every answer before a game comes at once.
const PATIENT: Duration = Duration::from_secs(5);

/// A time on a clock that no test waits for.
const FAR: Duration = Duration::from_secs(60);

/// How long the output of a scripted program stays open at most.
const LIFETIME: Duration = Duration::from_secs(40);

/// A depth limit of 5 and no other limit: the limits of these tests, where they do not matter.
const DEPTH_5: SearchLimits = SearchLimits {
    depth: Some(5),
    nodes: None,
    time: None,
};

/// Both sides can castle to both sides, White to move.
const WHITE_CAN_CASTLE: &str = "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R w KQkq - 0 1";

/// The same position when the kings or rooks have moved before: nobody may castle.
const NOBODY_MAY_CASTLE: &str = "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R w - - 0 1";

/// A white pawn on a7 that can promote on a8.
const PAWN_ON_A7: &str = "4k3/P7/8/8/8/8/8/4K3 w - - 0 1";

/// A white pawn on h7 that can promote on h8; a7 and a8 are empty.
const PAWN_ON_H7: &str = "4k3/7P/8/8/8/8/8/4K3 w - - 0 1";

/// A black rook on d2 next to the white king on e1: the king may take it, and may not go to e2.
const ROOK_NEXT_TO_THE_KING: &str = "4k3/8/8/8/8/8/3r4/4K3 w - - 0 1";

/// `count` milliseconds.
fn ms(count: u64) -> Duration {
    Duration::from_millis(count)
}

// ---------- the scripted program ----------

/// One thing the scripted program does.
#[derive(Clone, Debug)]
enum Said {
    /// It says this line (without its line ending).
    Line(String),
    /// Its output ends, as when the program dies.
    End,
}

/// What the scripted program does when it gets one command: each step with the time that passes
/// between the command and the step.
#[derive(Clone, Debug, Default)]
struct Reply {
    steps: Vec<(Duration, Said)>,
}

impl Reply {
    /// It says nothing: whoever waits for an answer to the command goes on waiting.
    fn silence() -> Reply {
        Reply::default()
    }

    /// It says `lines` at once.
    fn lines(lines: &[&str]) -> Reply {
        Reply::after(Duration::ZERO, lines)
    }

    /// It says `lines` once `delay` has passed since the command.
    fn after(delay: Duration, lines: &[&str]) -> Reply {
        Reply::silence().and_after(delay, lines)
    }

    /// Its output ends at once, without a line.
    fn end() -> Reply {
        Reply::silence().and_ends_after(Duration::ZERO)
    }

    /// It says `line` every `every`, the first time once `every` has passed since the command,
    /// for as long as `how_long`.
    fn repeating(line: &str, every: Duration, how_long: Duration) -> Reply {
        let mut reply = Reply::silence();
        let mut at = every;
        while at <= how_long {
            reply = reply.and_after(at, &[line]);
            at += every;
        }
        reply
    }

    /// The same reply, and it also says `lines` once `delay` has passed since the command.
    fn and_after(mut self, delay: Duration, lines: &[&str]) -> Reply {
        for line in lines {
            self.steps.push((delay, Said::Line(line.to_string())));
        }
        self
    }

    /// The same reply, and its output ends once `delay` has passed since the command.
    fn and_ends_after(mut self, delay: Duration) -> Reply {
        self.steps.push((delay, Said::End));
        self
    }
}

/// What the scripted program does with a command no test has scripted: `uci` and `isready` get
/// the usual answer at once, every other command gets none.
fn usual_reply(command: &str) -> Reply {
    match command {
        "uci" => Reply::lines(&["id name Scripted 1.0", "id author Nobody", "uciok"]),
        "isready" => Reply::lines(&["readyok"]),
        _ => Reply::silence(),
    }
}

/// Everything the scripted program has, behind one lock.
struct Inside {
    /// What it does with each command, by the command's first word: one reply per time it gets
    /// that command, the next one first.
    replies: HashMap<String, VecDeque<Reply>>,
    /// What was written to it and not flushed yet: it has not seen this.
    unflushed: Vec<u8>,
    /// Everything it got: what was written and flushed.
    got: Vec<u8>,
    /// How many of the commands it got it has replied to already.
    replied: usize,
    /// What it still does, each step with its moment, the earliest first.
    coming: Vec<(Instant, Said)>,
    /// True once its output has ended: a reader gets nothing more.
    ended: bool,
}

impl Inside {
    /// Adds a step at its moment: after the steps of the same or an earlier moment.
    fn schedule(&mut self, at: Instant, said: Said) {
        let place = self.coming.partition_point(|(moment, _)| *moment <= at);
        self.coming.insert(place, (at, said));
    }

    /// Hands the program what was written since the last flush, and lets it reply to every
    /// command that is new.
    fn flush(&mut self) {
        let flushed = std::mem::take(&mut self.unflushed);
        self.got.extend_from_slice(&flushed);
        let text = String::from_utf8_lossy(&self.got).into_owned();
        // only whole lines are commands
        let commands: Vec<&str> = text
            .split_inclusive('\n')
            .filter_map(|line| line.strip_suffix('\n'))
            .collect();
        let arrived = Instant::now();
        for command in &commands[self.replied..] {
            self.reply_to(command, arrived);
        }
        self.replied = commands.len();
    }

    /// Lets the program reply to one command that arrived at `arrived`: with the next reply
    /// scripted for it, or the usual one. `quit` ends its output.
    fn reply_to(&mut self, command: &str, arrived: Instant) {
        let word = command.split_whitespace().next().unwrap_or("");
        let scripted = self.replies.get_mut(word).and_then(VecDeque::pop_front);
        let reply = scripted.unwrap_or_else(|| usual_reply(word));
        for (delay, said) in reply.steps {
            self.schedule(arrived + delay, said);
        }
        if word == "quit" {
            self.ended = true;
        }
    }
}

/// The scripted program's inside, and the signal that it changed. Its output and its input share
/// it with the test.
type Shared = Arc<(Mutex<Inside>, Condvar)>;

/// The inside, locked. A test that failed while it held the lock does not keep the others out.
fn lock(shared: &Shared) -> MutexGuard<'_, Inside> {
    let (inside, _) = &**shared;
    inside.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends the program's output and wakes whoever reads it.
fn end(shared: &Shared) {
    lock(shared).ended = true;
    let (_, changed) = &**shared;
    changed.notify_all();
}

/// The scripted program, as the test that made it holds it. When the test is over (this value
/// is dropped) the program's output ends.
struct Program {
    shared: Shared,
}

impl Program {
    /// A running program that answers `uci` and `isready` the usual way, at once.
    fn new() -> Program {
        let inside = Inside {
            replies: HashMap::new(),
            unflushed: Vec::new(),
            got: Vec::new(),
            replied: 0,
            // nobody waits for it longer than its lifetime
            coming: vec![(Instant::now() + LIFETIME, Said::End)],
            ended: false,
        };
        Program {
            shared: Arc::new((Mutex::new(inside), Condvar::new())),
        }
    }

    /// The program does `reply` the next time it gets `command` (its first word) that is not
    /// scripted yet.
    fn on(self, command: &str, reply: Reply) -> Program {
        lock(&self.shared)
            .replies
            .entry(command.to_string())
            .or_default()
            .push_back(reply);
        self
    }

    /// The program answers its next `go` commands with these moves (UCI text), one each, at once.
    fn playing(self, moves: &[&str]) -> Program {
        moves.iter().fold(self, |program, text| {
            program.on("go", Reply::lines(&[&format!("bestmove {text}")]))
        })
    }

    /// Ends the program's output now, as when the program dies.
    fn end(&self) {
        end(&self.shared);
    }

    /// The program's output, for the adapter to read.
    fn answers(&self) -> Box<dyn BufRead + Send> {
        Box::new(Answers {
            shared: Arc::clone(&self.shared),
            line: Vec::new(),
            read: 0,
        })
    }

    /// The program's input, for the adapter to write to.
    fn input(&self) -> Box<dyn Write + Send> {
        Box::new(Input {
            shared: Arc::clone(&self.shared),
        })
    }
}

/// The test is over: nobody is left to say what the program does, so its output ends.
impl Drop for Program {
    fn drop(&mut self) {
        end(&self.shared);
    }
}

/// The program's next line with its line ending, or `None` when its output has ended. Waits while
/// the program runs and the moment of its next step has not come.
fn next_line(shared: &Shared) -> Option<Vec<u8>> {
    let (_, changed) = &**shared;
    let mut inside = lock(shared);
    loop {
        if inside.ended {
            return None;
        }
        let now = Instant::now();
        // the lifetime's end is always among the steps, so there is a next one
        let next = inside.coming.first().map_or(now, |(moment, _)| *moment);
        if next > now {
            inside = changed
                .wait_timeout(inside, next - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            continue;
        }
        if inside.coming.is_empty() {
            inside.ended = true;
            return None;
        }
        match inside.coming.remove(0).1 {
            Said::Line(line) => return Some(format!("{line}\n").into_bytes()),
            Said::End => {
                inside.ended = true;
                return None;
            }
        }
    }
}

/// The scripted program's output: gives its lines one at a time, as a pipe gives what the program
/// has said so far.
struct Answers {
    shared: Shared,
    /// The line that is being read, with its line ending.
    line: Vec<u8>,
    /// How many bytes of `line` were read already.
    read: usize,
}

impl Answers {
    /// Makes sure there is something left to read of the current line, taking the program's next
    /// line when it was read to its end. `false` when the program's output has ended.
    fn load(&mut self) -> bool {
        if self.read < self.line.len() {
            return true;
        }
        match next_line(&self.shared) {
            Some(line) => {
                self.line = line;
                self.read = 0;
                true
            }
            None => false,
        }
    }
}

impl Read for Answers {
    /// Gives at most the rest of the current line; nothing once the output has ended.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if !self.load() {
            return Ok(0);
        }
        let rest = &self.line[self.read..];
        let count = rest.len().min(buffer.len());
        buffer[..count].copy_from_slice(&rest[..count]);
        self.read += count;
        Ok(count)
    }
}

impl BufRead for Answers {
    /// The rest of the current line; empty once the output has ended.
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if !self.load() {
            return Ok(&[]);
        }
        Ok(&self.line[self.read..])
    }

    /// Marks `amount` bytes of the current line as read.
    fn consume(&mut self, amount: usize) {
        self.read = (self.read + amount).min(self.line.len());
    }
}

/// The scripted program's input. What is written stays here until it is flushed: only then the
/// program gets it and replies.
struct Input {
    shared: Shared,
}

impl Write for Input {
    /// Keeps the bytes until the next flush.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        lock(&self.shared).unflushed.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    /// Hands the program everything written so far.
    fn flush(&mut self) -> io::Result<()> {
        lock(&self.shared).flush();
        let (_, changed) = &*self.shared;
        changed.notify_all();
        Ok(())
    }
}

/// Closing the input hands the program what was still written, and ends its output: a program
/// ends when its input is closed.
impl Drop for Input {
    fn drop(&mut self) {
        lock(&self.shared).flush();
        end(&self.shared);
    }
}

// ---------- time ----------

/// Runs `work` on another thread and gives its result. Fails when it is not done after `LIMIT`,
/// so a player that waits forever fails the test instead of hanging it.
fn within_the_limit<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(work());
    });
    match receiver.recv_timeout(LIMIT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => panic!("not done within {LIMIT:?}"),
        // the work failed: fail this test with the same message
        Err(RecvTimeoutError::Disconnected) => match worker.join() {
            Err(failure) => std::panic::resume_unwind(failure),
            Ok(()) => panic!("the work ended without a result"),
        },
    }
}

/// The result of `work`, and how long it took.
fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let result = work();
    (result, started.elapsed())
}

/// Checks that something that has to wait for `set` took that long: not less, and at most `SOON`
/// more.
fn assert_waited(took: Duration, set: Duration, what: &str) {
    assert!(
        took >= set,
        "{what}: over after {took:?}, before {set:?} had passed"
    );
    assert!(
        took <= set + SOON,
        "{what}: took {took:?}, far longer than {set:?}"
    );
}

/// Checks that something that has nothing to wait for was over at once.
fn assert_at_once(took: Duration, what: &str) {
    assert!(took <= SOON, "{what}: took {took:?}");
}

// ---------- connecting a player ----------

/// The answer of `UciPlayer::connect_within` for a player called `name` without options that
/// talks to `program` and gives it `ready_time` for each answer before a game.
fn try_connect(
    name: &str,
    program: &Program,
    ready_time: Duration,
) -> Result<UciPlayer, RegistryError> {
    UciPlayer::connect_within(
        name,
        &[],
        DEPTH_5,
        program.answers(),
        program.input(),
        ready_time,
    )
}

/// The player called `name` that talks to `program`, with `ready_time`. Panics when starting is
/// an error.
fn connect_as(name: &str, program: &Program, ready_time: Duration) -> UciPlayer {
    match try_connect(name, program, ready_time) {
        Ok(player) => player,
        Err(error) => panic!("starting must work, but: {error}"),
    }
}

/// The player called `NAME` that talks to `program`, with the ready time `PATIENT`. Panics when
/// starting is an error.
fn connect(program: &Program) -> UciPlayer {
    connect_as(NAME, program, PATIENT)
}

/// Starts a player called `NAME` with `program` and `ready_time`, which must be an error. Gives
/// the error and how long starting took.
fn failed_start(program: &Program, ready_time: Duration) -> (RegistryError, Duration) {
    let (started, took) = timed(|| try_connect(NAME, program, ready_time));
    match started {
        Ok(_) => panic!("starting must be an error, but it worked after {took:?}"),
        Err(error) => (error, took),
    }
}

// ---------- positions, moves and clocks ----------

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

/// True when `mv` is one of the legal moves of `pos`.
fn is_legal(pos: &Position, mv: Move) -> bool {
    legal_moves(&mut pos.clone()).as_slice().contains(&mv)
}

/// The moves as UCI text (e.g. `e2e4`), to compare and for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// A moment of a game, as the game loop hands it to the player that is to move.
struct Moment {
    /// The position the game started from.
    start: Position,
    /// Every move played from `start` so far.
    moves: Vec<Move>,
    /// The position on the board: `start` after `moves`, with their history.
    pos: Position,
}

/// The moment after `moves` (UCI text) were played from the position of `fen`. Every move must be
/// legal.
fn moment(fen: &str, moves: &[&str]) -> Moment {
    let start = position(fen);
    let mut pos = start.clone();
    let mut played = Vec::new();
    for text in moves {
        let mv = legal(&pos, text);
        pos.make_move(mv);
        played.push(mv);
    }
    Moment {
        start,
        moves: played,
        pos,
    }
}

/// The start position with White to move, before any move.
fn whites_first_move() -> Moment {
    moment(START_FEN, &[])
}

/// The start position after `e2e4`: Black to move.
fn blacks_first_move() -> Moment {
    moment(START_FEN, &["e2e4"])
}

/// Asks `player` for its move at `at`, told `clock`.
fn ask(player: &mut UciPlayer, at: &Moment, clock: Option<Clock>) -> Option<Move> {
    player.next_move(&at.pos, &at.start, &at.moves, clock)
}

/// The clock where White has `white` left and Black `black`, without increments.
fn clock(white: Duration, black: Duration) -> Clock {
    Clock::new(white, black, Duration::ZERO, Duration::ZERO)
}

/// The clocks of a game where White starts with `white` and Black with `black`, without
/// increments, and where a clock may not go below zero at all.
fn time_control(white: Duration, black: Duration) -> TimeControl {
    TimeControl::new(
        SideTime::new(white, Duration::ZERO),
        SideTime::new(black, Duration::ZERO),
        Duration::ZERO,
    )
}

// ---------- a game through the game loop ----------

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

/// The moves of `record` as UCI text, in the order they were played.
fn played(record: &GameRecord) -> Vec<String> {
    let moves: Vec<Move> = record.moves().iter().map(|played| played.mv()).collect();
    texts(&moves)
}

/// Plays one game from the start position between two players called `ivory` (White) and `ebony`
/// (Black) that talk to these programs, and checks how it went: the result, the reason, the
/// moves that were played, and that exactly this game was saved. Gives how long the game took.
fn assert_game(
    white_program: &Program,
    black_program: &Program,
    time_control: Option<TimeControl>,
    result: GameResult,
    reason: Reason,
    moves: &[&str],
) -> Duration {
    let mut white = connect_as("ivory", white_program, PATIENT);
    let mut black = connect_as("ebony", black_program, PATIENT);
    let opening = Opening::new(position(START_FEN), Vec::new());
    let mut store = MemoryStore::default();
    let (game, took) =
        timed(|| play_game(&mut white, &mut black, &opening, time_control, &mut store));
    let record = game.unwrap_or_else(|error| panic!("the game must be played, but: {error}"));

    assert_eq!(record.white(), "ivory");
    assert_eq!(record.black(), "ebony");
    assert_eq!(record.result(), result);
    assert_eq!(record.reason(), reason);
    assert_eq!(played(&record), moves);

    assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
    let saved = &store.saved[0];
    assert_eq!(saved.white(), "ivory");
    assert_eq!(saved.black(), "ebony");
    assert_eq!(saved.result(), result);
    assert_eq!(saved.reason(), reason);
    assert_eq!(played(saved), moves);
    took
}

// ---------- before a game: the ready time ----------

// 1. `READY_TIME`, the time `start` and `connect` give, is 15 seconds.
#[test]
fn the_ready_time_is_fifteen_seconds() {
    assert_eq!(READY_TIME, Duration::from_secs(15));
}

// 2. A program that says nothing to `uci`: starting is an error with the engine's name, not
//    before the ready time has passed and soon after it.
#[test]
fn no_uciok_within_the_ready_time_is_an_error() {
    within_the_limit(|| {
        let program = Program::new().on("uci", Reply::silence());
        let (error, took) = failed_start(&program, ms(300));
        assert_eq!(error.name(), NAME);
        assert_waited(took, ms(300), "the wait for uciok");
    });
}

// 3. A program that answers `uci` and says nothing to `isready`: starting is an error with the
//    engine's name, not before the ready time has passed and soon after it.
#[test]
fn no_readyok_within_the_ready_time_is_an_error() {
    within_the_limit(|| {
        let program = Program::new().on("isready", Reply::silence());
        let (error, took) = failed_start(&program, ms(300));
        assert_eq!(error.name(), NAME);
        assert_waited(took, ms(300), "the wait for readyok");
    });
}

// 4. The wait for `readyok` has the whole ready time, whatever the wait for `uciok` took: `uciok`
//    comes late but in time, `readyok` never, and the error comes a whole ready time after that.
#[test]
fn the_wait_for_readyok_starts_when_isready_is_sent() {
    within_the_limit(|| {
        let program = Program::new()
            .on("uci", Reply::after(ms(200), &["uciok"]))
            .on("isready", Reply::silence());
        let (error, took) = failed_start(&program, ms(600));
        assert_eq!(error.name(), NAME);
        assert_waited(took, ms(200 + 600), "uciok after 200 ms, then no readyok");
    });
}

// 5. Both answers come late, each inside the ready time, together longer than it: starting works.
#[test]
fn each_answer_before_a_game_has_the_whole_ready_time() {
    within_the_limit(|| {
        let program = Program::new()
            .on(
                "uci",
                Reply::after(ms(600), &["id name Scripted 1.0", "uciok"]),
            )
            .on("isready", Reply::after(ms(600), &["readyok"]));
        let (started, took) = timed(|| try_connect(NAME, &program, ms(1000)));
        if let Err(error) = started {
            panic!("starting must work, but after {took:?}: {error}");
        }
        assert!(took >= ms(1200), "both answers were waited for: {took:?}");
    });
}

// 6. A program that keeps saying other lines and never the awaited one is an error after the
//    ready time all the same: instead of `uciok`, and instead of `readyok`.
#[test]
fn other_lines_do_not_stand_in_for_the_awaited_answer() {
    within_the_limit(|| {
        let loading = Reply::repeating("info string loading", ms(50), ms(4000));
        for command in ["uci", "isready"] {
            let program = Program::new().on(command, loading.clone());
            let (error, took) = failed_start(&program, ms(300));
            assert_eq!(error.name(), NAME, "after {command}");
            assert_waited(took, ms(300), &format!("the wait after {command}"));
        }
    });
}

// 7. An answer that comes late but inside the ready time is accepted: `uciok` after 100 ms and
//    `readyok` after 100 ms with a ready time of 2 seconds, and the player then plays.
#[test]
fn a_late_answer_inside_the_ready_time_is_accepted() {
    within_the_limit(|| {
        let program = Program::new()
            .on(
                "uci",
                Reply::lines(&["id name Scripted 1.0"]).and_after(ms(100), &["uciok"]),
            )
            .on(
                "isready",
                Reply::lines(&["info string loading"]).and_after(ms(100), &["readyok"]),
            )
            .playing(&["e2e4"]);
        let mut player = connect_as(NAME, &program, ms(2000));
        assert_eq!(player.name(), NAME);
        assert_eq!(player.new_game(), Ok(()));
        let at = whites_first_move();
        assert_eq!(ask(&mut player, &at, None), Some(legal(&at.pos, "e2e4")));
    });
}

// ---------- a new game ----------

// 8. A program that answers `isready`: `new_game()` is `Ok(())`, at once and when `readyok` comes
//    late but inside the ready time, game after game.
#[test]
fn a_new_game_with_readyok_in_time_is_ok() {
    within_the_limit(|| {
        let program = Program::new()
            // the first `isready` is the one of starting
            .on("isready", Reply::lines(&["readyok"]))
            .on("isready", Reply::lines(&["readyok"]))
            .on(
                "isready",
                Reply::lines(&["info string clearing"]).and_after(ms(100), &["readyok"]),
            );
        let mut player = connect_as(NAME, &program, ms(2000));
        assert_eq!(player.new_game(), Ok(()));
        let (ready, took) = timed(|| player.new_game());
        assert_eq!(ready, Ok(()));
        assert!(took >= ms(100), "readyok was waited for: {took:?}");
        assert_eq!(player.new_game(), Ok(()));
    });
}

// 9. A program that does not say `readyok` to the `isready` of a new game: `new_game()` is `Err`,
//    not before the ready time has passed and soon after it. It says nothing at all, or it keeps
//    saying other lines.
#[test]
fn a_new_game_without_readyok_in_the_ready_time_is_an_error() {
    within_the_limit(|| {
        let instead_of_readyok = [
            Reply::silence(),
            Reply::repeating("info string clearing", ms(50), ms(4000)),
        ];
        for reply in instead_of_readyok {
            let program = Program::new()
                // the first `isready` is the one of starting
                .on("isready", Reply::lines(&["readyok"]))
                .on("isready", reply);
            let mut player = connect_as(NAME, &program, ms(400));
            let (ready, took) = timed(|| player.new_game());
            assert!(ready.is_err(), "no readyok, but {ready:?}");
            assert_waited(took, ms(400), "the wait for the readyok of a new game");
        }
    });
}

// 10. A program whose output has ended: `new_game()` is `Err`, and it does not take the ready
//     time to notice. The output ended before the new game, it ends when the program gets
//     `ucinewgame`, or when it gets `isready`, after another line.
#[test]
fn a_new_game_after_the_output_ended_is_an_error() {
    within_the_limit(|| {
        let ended_before = Program::new();
        let mut player = connect(&ended_before);
        ended_before.end();
        let (ready, took) = timed(|| player.new_game());
        assert!(ready.is_err(), "the output ended before, but {ready:?}");
        assert!(took < PATIENT, "the output ended before: {took:?}");

        let ends_at_ucinewgame = Program::new().on("ucinewgame", Reply::end());
        let ends_at_isready = Program::new()
            // the first `isready` is the one of starting
            .on("isready", Reply::lines(&["readyok"]))
            .on(
                "isready",
                Reply::lines(&["info string going down"]).and_ends_after(Duration::ZERO),
            );
        for program in [ends_at_ucinewgame, ends_at_isready] {
            let mut player = connect(&program);
            let (ready, took) = timed(|| player.new_game());
            assert!(ready.is_err(), "the output ended, but {ready:?}");
            assert!(took < PATIENT, "the output ended: {took:?}");
        }
    });
}

// ---------- in a game: the program is gone ----------

// 11. The program's output ends before `bestmove`: no move. It ends when the program gets `go`,
//     after some lines of its search, or a while after `go` without a word. Without a clock.
#[test]
fn output_that_ends_before_bestmove_is_no_move() {
    within_the_limit(|| {
        let crashes = [
            Reply::end(),
            Reply::lines(&[
                "info depth 1 score cp 20 nodes 20 pv e2e4",
                "info depth 2 score cp 0 nodes 420 pv e2e4 e7e5",
            ])
            .and_ends_after(Duration::ZERO),
            Reply::after(ms(50), &["info depth 1 score cp 20 nodes 20 pv e2e4"])
                .and_ends_after(ms(150)),
            Reply::silence().and_ends_after(ms(150)),
        ];
        for (case, crash) in crashes.into_iter().enumerate() {
            let program = Program::new().on("go", crash);
            let mut player = connect(&program);
            assert_eq!(player.new_game(), Ok(()), "case {case}");
            let at = whites_first_move();
            assert_eq!(ask(&mut player, &at, None), None, "case {case}");
        }
    });
}

// 12. With a clock, output that ends before `bestmove` is no move as soon as it ends: nobody waits
//     for the clock. With White and with Black to move.
#[test]
fn output_that_ends_before_bestmove_is_noticed_before_the_clock_runs_out() {
    within_the_limit(|| {
        for at in [whites_first_move(), blacks_first_move()] {
            let program = Program::new().on("go", Reply::silence().and_ends_after(ms(100)));
            let mut player = connect(&program);
            assert_eq!(player.new_game(), Ok(()));
            let (answer, took) = timed(|| ask(&mut player, &at, Some(clock(FAR, FAR))));
            assert_eq!(answer, None);
            assert_at_once(took, "the output ended 100 ms after go");
        }
    });
}

// 13. Through the game loop, without clocks: the player whose program dies while it thinks loses
//     by `NoMove`, as White on the first move and as Black after White's move, and the game is
//     saved.
#[test]
fn a_program_that_dies_while_thinking_loses_by_no_move() {
    within_the_limit(|| {
        let dying = Program::new().on("go", Reply::silence().and_ends_after(ms(50)));
        let healthy = Program::new();
        assert_game(
            &dying,
            &healthy,
            None,
            GameResult::BlackWins,
            Reason::NoMove,
            &[],
        );

        let healthy = Program::new().playing(&["e2e4"]);
        let dying = Program::new().on(
            "go",
            Reply::lines(&["info depth 1 score cp 0 nodes 20 pv e7e5"])
                .and_ends_after(Duration::ZERO),
        );
        assert_game(
            &healthy,
            &dying,
            None,
            GameResult::WhiteWins,
            Reason::NoMove,
            &["e2e4"],
        );
    });
}

// 14. Through the game loop with clocks: a program that dies while it thinks, with a lot of time
//     left, still loses by `NoMove`, not on time, and the game is over at once.
#[test]
fn a_program_that_dies_with_time_on_its_clock_loses_by_no_move() {
    within_the_limit(|| {
        let healthy = Program::new().playing(&["e2e4"]);
        let dying = Program::new().on("go", Reply::end());
        let took = assert_game(
            &healthy,
            &dying,
            Some(time_control(FAR, FAR)),
            GameResult::WhiteWins,
            Reason::NoMove,
            &["e2e4"],
        );
        assert_at_once(took, "a game that ends when Black's program dies");
    });
}

// ---------- in a game: the program does not answer ----------

// 15. With a clock, a program that does not say `bestmove` is waited for until the clock of the
//     side to move is at zero, then it is no move: not before that time and soon after it. The
//     other side's clock and the increments are not part of the wait: the other clock is far
//     longer or far shorter, and the increments are long. With White and with Black to move, and
//     also when a `bestmove` comes long after the time.
#[test]
fn without_bestmove_the_wait_ends_when_the_movers_clock_is_at_zero() {
    within_the_limit(|| {
        let long = Duration::from_secs(10);
        // who is to move, White's time, Black's time, both increments, what the program does
        let cases = [
            (whites_first_move(), ms(200), FAR, long, Reply::silence()),
            (whites_first_move(), ms(350), ms(20), long, Reply::silence()),
            (blacks_first_move(), FAR, ms(200), long, Reply::silence()),
            (blacks_first_move(), ms(20), ms(350), long, Reply::silence()),
            (
                whites_first_move(),
                ms(250),
                FAR,
                Duration::ZERO,
                Reply::after(ms(3500), &["bestmove e2e4"]),
            ),
        ];
        for (case, (at, white, black, increment, reply)) in cases.into_iter().enumerate() {
            let movers_time = match at.pos.side_to_move() {
                Color::White => white,
                Color::Black => black,
            };
            let program = Program::new().on("go", reply);
            let mut player = connect(&program);
            assert_eq!(player.new_game(), Ok(()), "case {case}");

            let told = Clock::new(white, black, increment, increment);
            let (answer, took) = timed(|| ask(&mut player, &at, Some(told)));
            assert_eq!(answer, None, "case {case}");
            assert_waited(took, movers_time, &format!("case {case}"));
        }
    });
}

// 16. Lines that are not `bestmove` do not prolong the wait: a program that reports its search
//     again and again is no move when the mover's clock is at zero.
#[test]
fn other_lines_do_not_prolong_the_wait_for_a_move() {
    within_the_limit(|| {
        let thinking = Reply::repeating(
            "info depth 30 score cp 12 nodes 123456 pv e2e4 e7e5",
            ms(50),
            ms(4000),
        );
        let program = Program::new().on("go", thinking);
        let mut player = connect(&program);
        assert_eq!(player.new_game(), Ok(()));
        let at = whites_first_move();
        let (answer, took) = timed(|| ask(&mut player, &at, Some(clock(ms(300), FAR))));
        assert_eq!(answer, None);
        assert_waited(took, ms(300), "a program that only reports its search");
    });
}

// 17. Through the game loop with clocks that may not go below zero: the player whose program does
//     not answer loses by `Timeout` when its clock has run out, as White on the first move and as
//     Black after White's move, and the game is saved.
#[test]
fn a_program_that_does_not_answer_loses_on_time() {
    within_the_limit(|| {
        let silent = Program::new().on("go", Reply::silence());
        let healthy = Program::new();
        let took = assert_game(
            &silent,
            &healthy,
            Some(time_control(ms(300), FAR)),
            GameResult::BlackWins,
            Reason::Timeout,
            &[],
        );
        assert_waited(took, ms(300), "White's clock of 300 ms");

        let healthy = Program::new().playing(&["e2e4"]);
        let silent = Program::new().on(
            "go",
            Reply::repeating("info depth 9 score cp 0 nodes 9 pv e7e5", ms(50), ms(4000)),
        );
        let took = assert_game(
            &healthy,
            &silent,
            Some(time_control(FAR, ms(300))),
            GameResult::WhiteWins,
            Reason::Timeout,
            &["e2e4"],
        );
        assert_waited(took, ms(300), "Black's clock of 300 ms");
    });
}

// ---------- in a game: the answer comes ----------

// 18. A `bestmove` that comes inside the mover's time is the answer: after 100 ms with 5 seconds
//     left, with White and with Black to move, also when the other side's clock is at zero.
#[test]
fn a_bestmove_inside_the_movers_time_is_the_answer() {
    within_the_limit(|| {
        let five_seconds = Duration::from_secs(5);
        let cases = [
            (whites_first_move(), "e2e4", clock(five_seconds, FAR)),
            (
                whites_first_move(),
                "g1f3",
                clock(five_seconds, Duration::ZERO),
            ),
            (blacks_first_move(), "e7e5", clock(FAR, five_seconds)),
            (
                blacks_first_move(),
                "g8f6",
                clock(Duration::ZERO, five_seconds),
            ),
        ];
        for (at, text, told) in cases {
            let thinks = Reply::lines(&["info depth 1 score cp 0 nodes 20"])
                .and_after(ms(100), &[&format!("bestmove {text}")]);
            let program = Program::new().on("go", thinks);
            let mut player = connect(&program);
            assert_eq!(player.new_game(), Ok(()));
            let (answer, took) = timed(|| ask(&mut player, &at, Some(told)));
            assert_eq!(answer, Some(legal(&at.pos, text)), "{text}");
            assert!(
                took >= ms(100),
                "{text}: the answer was waited for: {took:?}"
            );
            assert_at_once(took, text);
        }
    });
}

// 19. Two programs that think a little before every move play a game with clocks to its end:
//     nobody loses on time.
#[test]
fn slow_answers_inside_the_time_play_a_whole_game() {
    within_the_limit(|| {
        let slowly = |text: &str| Reply::after(ms(60), &[&format!("bestmove {text}")]);
        let white = Program::new()
            .on("go", slowly("f2f3"))
            .on("go", slowly("g2g4"));
        let black = Program::new()
            .on("go", slowly("e7e5"))
            .on("go", slowly("d8h4"));
        let five_seconds = Duration::from_secs(5);
        assert_game(
            &white,
            &black,
            Some(time_control(five_seconds, five_seconds)),
            GameResult::BlackWins,
            Reason::Checkmate,
            &["f2f3", "e7e5", "g2g4", "d8h4"],
        );
    });
}

// 20. Without a clock there is no time for a move: an answer that comes after 300 ms is the
//     answer.
#[test]
fn without_a_clock_a_late_answer_is_still_the_answer() {
    within_the_limit(|| {
        let program = Program::new().on(
            "go",
            Reply::lines(&["info depth 1 score cp 0 nodes 20"])
                .and_after(ms(300), &["bestmove e2e4"]),
        );
        let mut player = connect(&program);
        assert_eq!(player.new_game(), Ok(()));
        let at = whites_first_move();
        let (answer, took) = timed(|| ask(&mut player, &at, None));
        assert_eq!(answer, Some(legal(&at.pos, "e2e4")));
        assert!(took >= ms(300), "the answer was waited for: {took:?}");
    });
}

// 21. The ready time is the time for an answer before a game, not for a move: a `bestmove` that
//     takes far longer than the ready time is the answer, without a clock and with time on the
//     clock.
#[test]
fn the_ready_time_is_not_the_time_for_a_move() {
    within_the_limit(|| {
        for told in [None, Some(clock(FAR, FAR))] {
            let program = Program::new().on("go", Reply::after(ms(1000), &["bestmove e2e4"]));
            let mut player = connect_as(NAME, &program, ms(400));
            assert_eq!(player.new_game(), Ok(()));
            let at = whites_first_move();
            assert_eq!(
                ask(&mut player, &at, told),
                Some(legal(&at.pos, "e2e4")),
                "told {told:?}"
            );
        }
    });
}

// ---------- a player that failed is gone ----------

/// Checks that `player` is gone: asked again, with a lot of time on the clock and without a
/// clock, it gives no move at once; it is not ready for a new game; and dropping it returns at
/// once.
fn assert_gone(mut player: UciPlayer, what: &str) {
    let at = moment(START_FEN, &["e2e4", "e7e5"]);
    for told in [Some(clock(FAR, FAR)), None] {
        let (answer, took) = timed(|| ask(&mut player, &at, told));
        assert_eq!(answer, None, "{what}: asked again, told {told:?}");
        assert_at_once(took, &format!("{what}: asked again, told {told:?}"));
    }
    let ready = player.new_game();
    assert!(ready.is_err(), "{what}: a new game, but {ready:?}");
    let ((), took) = timed(|| drop(player));
    assert_at_once(took, &format!("{what}: dropping the player"));
}

// 22. A player whose program's output ended in a game is gone: every later question gets no move
//     at once, a new game is an error, and dropping it returns at once.
#[test]
fn after_its_output_ended_in_a_game_the_player_is_gone() {
    within_the_limit(|| {
        let program = Program::new().on("go", Reply::end());
        let mut player = connect(&program);
        assert_eq!(player.new_game(), Ok(()));
        let at = whites_first_move();
        assert_eq!(ask(&mut player, &at, None), None);
        assert_gone(player, "the output ended");
    });
}

// 23. A player whose program did not answer in time is gone too, although its program would
//     answer everything that comes later.
#[test]
fn after_it_did_not_answer_in_time_the_player_is_gone() {
    within_the_limit(|| {
        let program = Program::new()
            .on("go", Reply::silence())
            .on("go", Reply::lines(&["bestmove g1f3"]))
            .on("go", Reply::lines(&["bestmove g1f3"]));
        let mut player = connect(&program);
        assert_eq!(player.new_game(), Ok(()));
        let at = whites_first_move();
        let (answer, took) = timed(|| ask(&mut player, &at, Some(clock(ms(200), FAR))));
        assert_eq!(answer, None);
        assert_waited(took, ms(200), "White's clock of 200 ms");
        assert_gone(player, "no answer in time");
    });
}

// 24. The answer the program was too late with is not the answer to anything later: it comes
//     right after the time, and the player still gives no move.
#[test]
fn an_answer_that_came_too_late_is_never_used() {
    within_the_limit(|| {
        let program = Program::new().on("go", Reply::after(ms(400), &["bestmove e2e4"]));
        let mut player = connect(&program);
        assert_eq!(player.new_game(), Ok(()));
        let at = whites_first_move();
        assert_eq!(ask(&mut player, &at, Some(clock(ms(200), FAR))), None);
        // by now the late `bestmove e2e4` has been said
        thread::sleep(ms(400));
        assert_eq!(ask(&mut player, &at, Some(clock(FAR, FAR))), None);
        assert_gone(player, "an answer after the time");
    });
}

// 25. Through the game loop: a player whose program died in one game gives no second game. The
//     second `play_game` is `NotReady` with that player's name, as White and as Black, and only
//     the first game is saved.
#[test]
fn a_player_whose_program_died_gives_no_second_game() {
    within_the_limit(|| {
        let dying = Program::new().on("go", Reply::end());
        let healthy = Program::new().playing(&["e2e4"]);
        let mut gone = connect_as("ivory", &dying, PATIENT);
        let mut other = connect_as("ebony", &healthy, PATIENT);
        let opening = Opening::new(position(START_FEN), Vec::new());
        let mut store = MemoryStore::default();

        let first = play_game(&mut gone, &mut other, &opening, None, &mut store)
            .unwrap_or_else(|error| panic!("the first game must be played, but: {error}"));
        assert_eq!(first.result(), GameResult::BlackWins);
        assert_eq!(first.reason(), Reason::NoMove);
        assert_eq!(store.saved.len(), 1);

        let second = play_game(&mut gone, &mut other, &opening, None, &mut store);
        assert_not_ready(second, "ivory");
        assert_eq!(store.saved.len(), 1, "the second game must not be saved");

        // the same with the colors swapped
        let third = play_game(&mut other, &mut gone, &opening, None, &mut store);
        assert_not_ready(third, "ivory");
        assert_eq!(store.saved.len(), 1, "the third game must not be saved");
    });
}

// 26. The same for a player whose program did not answer in time: it lost the first game on
//     time, and the second `play_game` is `NotReady` with its name and is not saved.
#[test]
fn a_player_that_lost_on_time_gives_no_second_game() {
    within_the_limit(|| {
        let healthy = Program::new().playing(&["e2e4"]);
        let silent = Program::new().on("go", Reply::silence());
        let mut other = connect_as("ivory", &healthy, PATIENT);
        let mut gone = connect_as("ebony", &silent, PATIENT);
        let opening = Opening::new(position(START_FEN), Vec::new());
        let clocks = Some(time_control(FAR, ms(250)));
        let mut store = MemoryStore::default();

        let first = play_game(&mut other, &mut gone, &opening, clocks, &mut store)
            .unwrap_or_else(|error| panic!("the first game must be played, but: {error}"));
        assert_eq!(first.result(), GameResult::WhiteWins);
        assert_eq!(first.reason(), Reason::Timeout);
        assert_eq!(store.saved.len(), 1);

        let second = play_game(&mut other, &mut gone, &opening, clocks, &mut store);
        assert_not_ready(second, "ebony");
        assert_eq!(store.saved.len(), 1, "the second game must not be saved");
    });
}

/// Checks that a game was not played because the player called `name` was not ready: the error
/// names it, says what went wrong, and is written `NAME is not ready: PROBLEM`.
fn assert_not_ready(game: Result<GameRecord, GameError>, name: &str) {
    match game {
        Err(GameError::NotReady { player, problem }) => {
            assert_eq!(player, name);
            assert!(!problem.is_empty(), "the error must say what went wrong");
            let error = GameError::NotReady {
                player,
                problem: problem.clone(),
            };
            assert_eq!(error.to_string(), format!("{name} is not ready: {problem}"));
        }
        Err(other) => panic!("{name} is not ready, but the error is: {other}"),
        Ok(record) => panic!(
            "{name} is not ready, but a game was played: {:?} by {:?}",
            record.result(),
            record.reason()
        ),
    }
}

// ---------- in a game: a move that is not legal ----------

// 27. A `bestmove` whose text is a move, but not a legal one in the position, is given as a move
//     with that text which is not among the legal moves: the game loop then sees an illegal move.
#[test]
fn a_move_that_is_not_legal_is_given_as_the_move_it_says() {
    within_the_limit(|| {
        // what it is, the start position, the moves played from it, the program's answer
        let cases: [(&str, &str, &[&str], &str); 12] = [
            ("a pawn three squares forward", START_FEN, &[], "e2e5"),
            ("castling through its own pieces", START_FEN, &[], "e1g1"),
            (
                "castling king-side when it may not castle",
                NOBODY_MAY_CASTLE,
                &[],
                "e1g1",
            ),
            (
                "castling queen-side when it may not castle",
                NOBODY_MAY_CASTLE,
                &[],
                "e1c1",
            ),
            ("a promotion without a pawn there", PAWN_ON_H7, &[], "a7a8q"),
            ("a pawn to the last row as itself", PAWN_ON_A7, &[], "a7a8"),
            ("a piece of the other side", START_FEN, &[], "e7e5"),
            ("a move from an empty square", START_FEN, &[], "e4e5"),
            ("a knight that moves like a bishop", START_FEN, &[], "g1e3"),
            (
                "the king next to the rook that checks there",
                ROOK_NEXT_TO_THE_KING,
                &[],
                "e1e2",
            ),
            (
                "Black's pawn three squares forward",
                START_FEN,
                &["e2e4"],
                "e7e4",
            ),
            (
                "White's move again when Black is to move",
                START_FEN,
                &["e2e4"],
                "d2d4",
            ),
        ];
        for (what, fen, moves, text) in cases {
            let at = moment(fen, moves);
            let none_has_that_text = legal_moves(&mut at.pos.clone())
                .as_slice()
                .iter()
                .all(|mv| mv.to_string() != text);
            assert!(none_has_that_text, "{what}: the test's own position");

            let program = Program::new().playing(&[text]);
            let mut player = connect(&program);
            assert_eq!(player.new_game(), Ok(()), "{what}");
            let answer = ask(&mut player, &at, None)
                .unwrap_or_else(|| panic!("{what}: {text} must be given as a move"));
            assert_eq!(answer.to_string(), text, "{what}");
            assert!(!is_legal(&at.pos, answer), "{what}: {text} is not legal");
        }
    });
}

// 28. The same for a move with a promotion letter that is no promotion in the position: the text
//     is a move, so it is given as a move with that text.
#[test]
fn a_promotion_letter_on_a_move_that_is_no_promotion_is_still_a_move() {
    within_the_limit(|| {
        let at = whites_first_move();
        let program = Program::new().playing(&["e2e4q"]);
        let mut player = connect(&program);
        assert_eq!(player.new_game(), Ok(()));
        let answer = ask(&mut player, &at, None).expect("e2e4q must be given as a move");
        assert_eq!(answer.to_string(), "e2e4q");
        assert!(!is_legal(&at.pos, answer));
    });
}

// 29. Through the game loop: the player whose program sends a move that is not legal loses by
//     `IllegalMove`, as White on the first move and as Black after White's move, and the game is
//     saved.
#[test]
fn a_program_that_sends_an_illegal_move_loses_by_illegal_move() {
    within_the_limit(|| {
        let cheating = Program::new().playing(&["e2e5"]);
        let honest = Program::new();
        assert_game(
            &cheating,
            &honest,
            None,
            GameResult::BlackWins,
            Reason::IllegalMove,
            &[],
        );

        let honest = Program::new().playing(&["e2e4"]);
        let cheating = Program::new().playing(&["e8g8"]);
        assert_game(
            &honest,
            &cheating,
            Some(time_control(FAR, FAR)),
            GameResult::WhiteWins,
            Reason::IllegalMove,
            &["e2e4"],
        );
    });
}

// 30. A `bestmove` whose text is not a move at all is no move: letters that are no squares, one
//     square alone, a square that is not on the board, a promotion to a king, too many letters,
//     nothing after `bestmove`, and the two ways a program says it has no move.
#[test]
fn text_that_is_not_a_move_is_no_move() {
    within_the_limit(|| {
        let lines = [
            "bestmove xyz",
            "bestmove e2",
            "bestmove e2e9",
            "bestmove e0e4",
            "bestmove i2e4",
            "bestmove e7e8k",
            "bestmove e2e4qq",
            "bestmove",
            "bestmove   ",
            "bestmove (none)",
            "bestmove 0000",
        ];
        for fen in [START_FEN, PAWN_ON_A7] {
            for line in lines {
                let at = moment(fen, &[]);
                let program = Program::new().on("go", Reply::lines(&[line]));
                let mut player = connect(&program);
                assert_eq!(player.new_game(), Ok(()), "{line:?}");
                let (answer, took) = timed(|| ask(&mut player, &at, None));
                assert_eq!(answer, None, "{line:?} in {fen}");
                assert_at_once(took, line);
            }
        }
    });
}

// 31. Through the game loop: the player whose program answers with text that is not a move loses
//     by `NoMove`, as White and as Black, and the game is saved.
#[test]
fn a_program_that_sends_no_move_at_all_loses_by_no_move() {
    within_the_limit(|| {
        for line in ["bestmove xyz", "bestmove", "bestmove (none)"] {
            let confused = Program::new().on("go", Reply::lines(&[line]));
            let healthy = Program::new();
            assert_game(
                &confused,
                &healthy,
                None,
                GameResult::BlackWins,
                Reason::NoMove,
                &[],
            );
        }

        let healthy = Program::new().playing(&["e2e4"]);
        let confused = Program::new().on("go", Reply::lines(&["bestmove e7e8k"]));
        assert_game(
            &healthy,
            &confused,
            Some(time_control(FAR, FAR)),
            GameResult::WhiteWins,
            Reason::NoMove,
            &["e2e4"],
        );
    });
}

// 32. A legal move is still given as the legal move of the position, of its own kind: castling
//     where it is legal, a promotion, and a plain move.
#[test]
fn a_legal_move_is_still_the_legal_move_of_the_position() {
    within_the_limit(|| {
        let cases = [
            (WHITE_CAN_CASTLE, "e1g1", Some(KING_CASTLE)),
            (PAWN_ON_A7, "a7a8q", Some(QUEEN_PROMOTION)),
            (START_FEN, "e2e4", None),
            (ROOK_NEXT_TO_THE_KING, "e1d2", None),
        ];
        for (fen, text, kind) in cases {
            let at = moment(fen, &[]);
            let expected = legal(&at.pos, text);
            if let Some(kind) = kind {
                assert_eq!(expected.flag(), kind, "{text}: the test's own position");
            }
            let program = Program::new().playing(&[text]);
            let mut player = connect(&program);
            assert_eq!(player.new_game(), Ok(()), "{text}");
            assert_eq!(ask(&mut player, &at, None), Some(expected), "{text}");
        }
    });
}
