//! # An outside UCI program plays through the adapter (arena, Jira B3: `UciPlayer`)
//!
//! **What is tested.** `UciPlayer::connect(name, options, limits, answers, commands)` and the
//! `Player` it gives, talking to a scripted program in memory.
//! - starting: `uci`, then nothing more until `uciok` was read, then one `setoption` per option in
//!   the order given, then `isready`, and `readyok` is read; the other lines before `uciok` are
//!   skipped; without options there is no `setoption`;
//! - option values: `true` / `false`, the number, the text as it is; names and text with spaces;
//! - an option the program did not announce is an error that names it; output that ends before
//!   `uciok`, or before `readyok`, is an error with the engine's name;
//! - the player's name is the one it was given, not the program's `id name`; a connected player
//!   has no process id;
//! - every command is one line ending in `\n`; answers ending in `\r\n` or in spaces are read the
//!   same;
//! - a new game: `ucinewgame`, then `isready`, and `readyok` is read;
//! - a move: `position fen <start> moves ...` with the whole game so far, before every `go`, and
//!   without the word `moves` when no move was played; then one `go` line with the clock's four
//!   parts and the limits that are set, in a fixed order, times in whole milliseconds rounded
//!   down, and `go movetime 1000` when there is no clock and no limit;
//! - the answer: the lines before `bestmove` are skipped, the ponder move is not the answer, the
//!   move is the legal move of the position with that text (promotions, castling, en passant,
//!   double pawn pushes, captures), and `(none)` and `0000` are no move;
//! - Black to move, start positions from a FEN, two games in a row, and a whole game of two
//!   programs through `play_game`;
//! - dropping the player sends `quit`.
//!
//! **The scripted program.** `Program` stands in for the outside program. A test tells it what to
//! say when it gets a command (`uci`, `isready`, `go`); without that it says what a program
//! usually says to `uci` and `isready`, and nothing to the rest. It behaves like a program behind
//! a pipe:
//! - it only gets a command once the command is flushed, so a command that is written but not
//!   flushed is never answered;
//! - while it runs and has nothing to say, whoever reads its output waits; after `STARVED` the
//!   test fails instead of hanging;
//! - its output ends when a test says so, after `quit`, and when its input is closed.
//!
//! It keeps every command it got, and what had been written to it at the moment each of its
//! answer lines was read.
//!
//! Run only these tests with `cargo test -p arena --test uci_player_tests`.

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, Read, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use arena::config::OptionSetting;
use arena::engines::RegistryError;
use arena::game::{Clock, Player, SideTime, TimeControl, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use arena::uci_player::UciPlayer;
use board::movegen::legal_moves;
use board::moves::{
    BISHOP_PROMOTION, CAPTURE, DOUBLE_PAWN_PUSH, EN_PASSANT, KING_CASTLE, KNIGHT_PROMOTION, Move,
    QUEEN_CASTLE, QUEEN_PROMOTION, QUEEN_PROMOTION_CAPTURE, QUIET, ROOK_PROMOTION,
};
use board::position::{Position, START_FEN};
use engine_api::SearchLimits;

/// The name the tests give their player: not the name the scripted program calls itself.
const NAME: &str = "sparring";

/// How long the scripted program lets its reader wait for an answer it has no reason to give,
/// before the test fails.
const STARVED: Duration = Duration::from_secs(5);

/// A depth limit of 5 and no other limit: the limits of the tests where they do not matter.
const DEPTH_5: SearchLimits = SearchLimits {
    depth: Some(5),
    nodes: None,
    time: None,
};

/// How a program announces the option `Hash`.
const HASH: &str = "option name Hash type spin default 16 min 1 max 1024";

/// How a program announces the option `Skill Level`, whose name has a space.
const SKILL_LEVEL: &str = "option name Skill Level type spin default 20 min 0 max 20";

/// How a program announces the option `UCI_LimitStrength`.
const LIMIT_STRENGTH: &str = "option name UCI_LimitStrength type check default false";

/// How a program announces the option `UCI_Elo`.
const ELO: &str = "option name UCI_Elo type spin default 1320 min 1320 max 3190";

/// How a program announces the option `SyzygyPath`, whose value is text.
const SYZYGY_PATH: &str = "option name SyzygyPath type string default <empty>";

/// How a program announces the option `Ponder`.
const PONDER: &str = "option name Ponder type check default false";

/// How a program announces the option `Contempt`, whose value can be below zero.
const CONTEMPT: &str = "option name Contempt type spin default 0 min -100 max 100";

/// Both sides develop and castle king-side: 16 moves from the start position, White to move
/// after them.
const LONG_LINE: [&str; 16] = [
    "e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "f8c5", "e1g1", "g8f6", "d2d3", "e8g8", "c1g5", "h7h6",
    "g5h4", "d7d6", "b1c3", "c8g4",
];

/// A white pawn on a7 that can promote on a8.
const PAWN_ON_A7: &str = "4k3/P7/8/8/8/8/8/4K3 w - - 0 1";

/// The same pawn with a black rook on b8, which it can take while promoting.
const PAWN_ON_A7_ROOK_ON_B8: &str = "1r2k3/P7/8/8/8/8/8/4K3 w - - 0 1";

/// A black pawn on a2 that can promote on a1, Black to move.
const BLACK_PAWN_ON_A2: &str = "4k3/8/8/8/8/8/p7/4K3 b - - 0 1";

/// Both sides can castle to both sides, White to move.
const WHITE_CAN_CASTLE: &str = "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R w KQkq - 0 1";

/// Both sides can castle to both sides, Black to move.
const BLACK_CAN_CASTLE: &str = "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R b KQkq - 0 1";

/// Black to move: after `d7d5` the white pawn on e5 can take it en passant (e5d6).
const BEFORE_BLACKS_DOUBLE_PUSH: &str = "4k3/3p4/8/4P3/8/8/8/4K3 b - - 0 1";

/// White to move: after `e2e4` the black pawn on d4 can take it en passant (d4e3).
const BEFORE_WHITES_DOUBLE_PUSH: &str = "4k3/8/8/8/3p4/8/4P3/4K3 w - - 0 1";

/// The white pawn on e5 can take en passant on d6: the FEN itself names the square.
const EN_PASSANT_IN_THE_FEN: &str = "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1";

/// Black to move mates with `Ra1#` (a8a1): the white king is shut in by its own pawns.
const BLACK_MATES_IN_ONE: &str = "r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1";

// ---------- the scripted program ----------

/// What the scripted program says when it gets one command.
#[derive(Clone, Debug)]
struct Reply {
    /// The lines it says, in order, without their line ending.
    lines: Vec<String>,
    /// True when its output ends after these lines, as when the program dies.
    then_ends: bool,
}

/// What the scripted program says to a command no test has scripted: `uci` and `isready` get the
/// usual answer, every other command gets none.
fn usual_reply(command: &str) -> Option<Reply> {
    let lines: &[&str] = match command {
        "uci" => &["id name Scripted 1.0", "id author Nobody", "uciok"],
        "isready" => &["readyok"],
        _ => return None,
    };
    Some(Reply {
        lines: lines.iter().map(|line| line.to_string()).collect(),
        then_ends: false,
    })
}

/// Everything the scripted program has, behind one lock: its script, what was written to it and
/// what it said.
struct Inside {
    /// What it says to each command, by the command's first word: one reply per time it gets
    /// that command, the next one first.
    replies: HashMap<String, VecDeque<Reply>>,
    /// How its answer lines end.
    line_ending: String,
    /// What was written to it and not flushed yet: it has not seen this.
    unflushed: Vec<u8>,
    /// Everything it got: what was written and flushed.
    got: Vec<u8>,
    /// How many of the commands it got it has answered already.
    answered: usize,
    /// The answer lines nobody has read yet, the next one first, without their line ending.
    waiting: VecDeque<String>,
    /// Every answer line that was read, without the spaces around it, each with everything that
    /// had been written to the program at that moment, flushed or not.
    taken: Vec<(String, String)>,
    /// True once its output has ended: after the lines still waiting, a reader gets nothing more.
    ended: bool,
}

impl Inside {
    /// Everything written to the program so far, flushed or not.
    fn written(&self) -> String {
        let mut written = self.got.clone();
        written.extend_from_slice(&self.unflushed);
        String::from_utf8_lossy(&written).into_owned()
    }

    /// The commands the program got: the whole lines of what was flushed, without their `\n`.
    fn commands(&self) -> Vec<String> {
        String::from_utf8_lossy(&self.got)
            .split_inclusive('\n')
            .filter_map(|line| line.strip_suffix('\n'))
            .map(str::to_string)
            .collect()
    }

    /// Hands the program what was written since the last flush, and lets it answer every command
    /// that is new.
    fn flush(&mut self) {
        let flushed = std::mem::take(&mut self.unflushed);
        self.got.extend_from_slice(&flushed);
        let commands = self.commands();
        for command in &commands[self.answered..] {
            self.answer(command);
        }
        self.answered = commands.len();
    }

    /// Lets the program answer one command: with the next reply scripted for it, or the usual
    /// one. A program whose output has ended answers nothing, and `quit` ends its output.
    fn answer(&mut self, command: &str) {
        if self.ended {
            return;
        }
        let word = command.split_whitespace().next().unwrap_or("");
        let scripted = self.replies.get_mut(word).and_then(VecDeque::pop_front);
        if let Some(reply) = scripted.or_else(|| usual_reply(word)) {
            self.waiting.extend(reply.lines);
            self.ended = reply.then_ends;
        }
        if word == "quit" {
            self.ended = true;
        }
    }
}

/// The scripted program: a handle that the test, the program's output and the program's input
/// all share.
#[derive(Clone)]
struct Program {
    /// The program's inside, and the signal that it changed (it said something, or it ended).
    inside: Arc<(Mutex<Inside>, Condvar)>,
}

impl Program {
    /// A running program that answers `uci` and `isready` the usual way and announces no option.
    fn new() -> Program {
        let inside = Inside {
            replies: HashMap::new(),
            line_ending: "\n".to_string(),
            unflushed: Vec::new(),
            got: Vec::new(),
            answered: 0,
            waiting: VecDeque::new(),
            taken: Vec::new(),
            ended: false,
        };
        Program {
            inside: Arc::new((Mutex::new(inside), Condvar::new())),
        }
    }

    /// A program whose output has already ended without a line: it died as it started.
    fn dead() -> Program {
        let program = Program::new();
        program.lock().ended = true;
        program
    }

    /// The program's inside, locked. A test that failed while it held the lock does not keep the
    /// others out.
    fn lock(&self) -> MutexGuard<'_, Inside> {
        let (inside, _) = &*self.inside;
        inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds one reply to `command` (its first word) to the script.
    fn script(self, command: &str, lines: &[&str], then_ends: bool) -> Program {
        let reply = Reply {
            lines: lines.iter().map(|line| line.to_string()).collect(),
            then_ends,
        };
        self.lock()
            .replies
            .entry(command.to_string())
            .or_default()
            .push_back(reply);
        self
    }

    /// The program says `lines` the next time it gets `command` that is not scripted yet.
    fn saying(self, command: &str, lines: &[&str]) -> Program {
        self.script(command, lines, false)
    }

    /// The program says `lines` the next time it gets `command` that is not scripted yet, and
    /// then its output ends.
    fn ending_after(self, command: &str, lines: &[&str]) -> Program {
        self.script(command, lines, true)
    }

    /// The program answers `uci` with its name, its author, these `option` lines and `uciok`.
    fn announcing(self, options: &[&str]) -> Program {
        let mut lines = vec!["id name Scripted 1.0", "id author Nobody"];
        lines.extend_from_slice(options);
        lines.push("uciok");
        self.saying("uci", &lines)
    }

    /// The program answers its next `go` commands with these moves (UCI text), one each.
    fn playing(self, moves: &[&str]) -> Program {
        moves.iter().fold(self, |program, text| {
            program.saying("go", &[&format!("bestmove {text}")])
        })
    }

    /// The program says `lines` by itself as it starts, before it gets any command.
    fn greeting(self, lines: &[&str]) -> Program {
        self.lock()
            .waiting
            .extend(lines.iter().map(|line| line.to_string()));
        self
    }

    /// The program ends each of its lines with `ending` instead of `\n`.
    fn line_ending(self, ending: &str) -> Program {
        self.lock().line_ending = ending.to_string();
        self
    }

    /// The program's output, for the adapter to read.
    fn answers(&self) -> Box<dyn BufRead + Send> {
        Box::new(Answers {
            program: self.clone(),
            line: Vec::new(),
            read: 0,
        })
    }

    /// The program's input, for the adapter to write to.
    fn input(&self) -> Box<dyn Write + Send> {
        Box::new(Input {
            program: self.clone(),
        })
    }

    /// The commands the program got so far, in order, each without its `\n`.
    fn commands(&self) -> Vec<String> {
        self.lock().commands()
    }

    /// Everything the program got so far, byte for byte, as text.
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.lock().got).into_owned()
    }

    /// The answer lines the program said that nobody has read yet.
    fn unread(&self) -> Vec<String> {
        self.lock().waiting.iter().cloned().collect()
    }

    /// Everything that had been written to the program, flushed or not, at the moment its answer
    /// line `answer` was read. Panics when no such line was read.
    fn written_when_read(&self, answer: &str) -> String {
        let taken = self.lock().taken.clone();
        match taken.iter().find(|(line, _)| line == answer) {
            Some((_, written)) => written.clone(),
            None => panic!("the line {answer:?} was never read, only {taken:?}"),
        }
    }

    /// The program's next answer line with its line ending, or `None` when its output has ended.
    /// Waits while the program runs and has nothing to say; after `STARVED` the test fails.
    fn next_answer(&self) -> Option<Vec<u8>> {
        let (_, changed) = &*self.inside;
        let mut inside = self.lock();
        let deadline = Instant::now() + STARVED;
        loop {
            if let Some(line) = inside.waiting.pop_front() {
                let written = inside.written();
                inside.taken.push((line.trim().to_string(), written));
                return Some(format!("{line}{}", inside.line_ending).into_bytes());
            }
            if inside.ended {
                return None;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let commands = inside.commands();
                let unflushed = String::from_utf8_lossy(&inside.unflushed).into_owned();
                // the lock is given back before the panic, so the test can still read the program
                drop(inside);
                panic!(
                    "an answer was waited for, but the scripted program has nothing to say: it \
                     got {commands:?}, and {unflushed:?} was written but not flushed"
                );
            }
            inside = changed
                .wait_timeout(inside, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// The scripted program's output: gives its answer lines one at a time, as a pipe gives what the
/// program has said so far.
struct Answers {
    program: Program,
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
        match self.program.next_answer() {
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
/// program gets it and answers.
struct Input {
    program: Program,
}

impl Write for Input {
    /// Keeps the bytes until the next flush.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.program.lock().unflushed.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    /// Hands the program everything written so far.
    fn flush(&mut self) -> io::Result<()> {
        self.program.lock().flush();
        let (_, changed) = &*self.program.inside;
        changed.notify_all();
        Ok(())
    }
}

/// Closing the input hands the program what was still written, and ends its output: a program
/// ends when its input is closed.
impl Drop for Input {
    fn drop(&mut self) {
        {
            let mut inside = self.program.lock();
            inside.flush();
            inside.ended = true;
        }
        let (_, changed) = &*self.program.inside;
        changed.notify_all();
    }
}

// ---------- connecting a player ----------

/// The answer of `UciPlayer::connect` for a player called `NAME` that talks to `program`.
fn try_connect(
    program: &Program,
    options: &[(String, OptionSetting)],
    limits: SearchLimits,
) -> Result<UciPlayer, RegistryError> {
    UciPlayer::connect(NAME, options, limits, program.answers(), program.input())
}

/// The player called `NAME` that talks to `program`. Panics when starting is an error.
fn connect(
    program: &Program,
    options: &[(String, OptionSetting)],
    limits: SearchLimits,
) -> UciPlayer {
    match try_connect(program, options, limits) {
        Ok(player) => player,
        Err(error) => panic!("starting must work, but: {error}"),
    }
}

/// The error of starting a player with `program` and `options`. Panics when starting works.
fn error_of(program: &Program, options: &[(String, OptionSetting)]) -> RegistryError {
    match try_connect(program, options, DEPTH_5) {
        Ok(_) => panic!(
            "starting must be an error; the program got {:?}",
            program.commands()
        ),
        Err(error) => error,
    }
}

/// Checks that `error` is the error of the engine called `NAME`.
fn assert_names_the_engine(error: &RegistryError, case: &str) {
    assert_eq!(error.name(), NAME, "{case}");
    let text = error.to_string();
    assert!(text.starts_with("engine sparring: "), "{case}: {text}");
}

/// The option called `name` set to `setting`, as `connect` takes it.
fn option(name: &str, setting: OptionSetting) -> (String, OptionSetting) {
    (name.to_string(), setting)
}

/// The option called `name` set to the text `value`.
fn text_option(name: &str, value: &str) -> (String, OptionSetting) {
    option(name, OptionSetting::Text(value.to_string()))
}

// ---------- positions, moves and limits ----------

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

/// Asks `player` for its move at `at`, told `clock`.
fn ask(player: &mut UciPlayer, at: &Moment, clock: Option<Clock>) -> Option<Move> {
    player.next_move(&at.pos, &at.start, &at.moves, clock)
}

/// Asks a new player with `limits` once, at `at` and told `clock`, while its program answers
/// `go` with `reply`. Gives the player's answer and the commands this one question sent.
fn ask_once(
    at: &Moment,
    clock: Option<Clock>,
    limits: SearchLimits,
    reply: &[&str],
) -> (Option<Move>, Vec<String>) {
    let program = Program::new().saying("go", reply);
    let mut player = connect(&program, &[], limits);
    let before = program.commands().len();
    let answer = ask(&mut player, at, clock);
    (answer, program.commands()[before..].to_vec())
}

/// The `go` line a player with `limits` sends when it is asked in the start position, told
/// `clock`. Also checks that the question sent a `position` line and this `go` line, nothing else.
fn go_line(clock: Option<Clock>, limits: SearchLimits) -> String {
    let at = moment(START_FEN, &[]);
    let (answer, sent) = ask_once(&at, clock, limits, &["bestmove e2e4"]);
    assert_eq!(answer, Some(legal(&at.pos, "e2e4")));
    assert_eq!(sent.len(), 2, "a position line and a go line: {sent:?}");
    assert!(sent[0].starts_with("position fen "), "{sent:?}");
    sent[1].clone()
}

/// The limits with these three parts, the time in milliseconds.
fn limits(depth: Option<u32>, nodes: Option<u64>, time_ms: Option<u64>) -> SearchLimits {
    SearchLimits {
        depth,
        nodes,
        time: time_ms.map(Duration::from_millis),
    }
}

/// The clock where White has `white` left and Black `black`, with the increments `white_inc` and
/// `black_inc`, all in milliseconds.
fn clock_ms(white: u64, black: u64, white_inc: u64, black_inc: u64) -> Clock {
    Clock::new(
        Duration::from_millis(white),
        Duration::from_millis(black),
        Duration::from_millis(white_inc),
        Duration::from_millis(black_inc),
    )
}

// ---------- the store, for the game through the game loop ----------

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

// ---------- the test positions ----------

// 1. The positions of this file are written back as FEN exactly as the tests wrote them, so the
//    `position` lines the tests expect can be written out in full.
#[test]
fn the_test_positions_are_written_back_as_they_were_read() {
    for fen in [
        START_FEN,
        PAWN_ON_A7,
        PAWN_ON_A7_ROOK_ON_B8,
        BLACK_PAWN_ON_A2,
        WHITE_CAN_CASTLE,
        BLACK_CAN_CASTLE,
        BEFORE_BLACKS_DOUBLE_PUSH,
        BEFORE_WHITES_DOUBLE_PUSH,
        EN_PASSANT_IN_THE_FEN,
        BLACK_MATES_IN_ONE,
    ] {
        assert_eq!(position(fen).to_fen(), fen);
    }
}

// ---------- starting ----------

// 2. Without options the start-up conversation is `uci`, then `isready`: no `setoption`. When
//    starting returns, both answers have been read.
#[test]
fn starting_without_options_sends_uci_then_isready() {
    let program = Program::new();
    let _player = connect(&program, &[], DEPTH_5);
    assert_eq!(program.commands(), ["uci", "isready"]);
    assert!(
        program.unread().is_empty(),
        "not read: {:?}",
        program.unread()
    );
}

// 3. Everything the program says before `uciok` that is not `uciok` is skipped: a banner it
//    prints by itself, its name and author, option lines, lines nobody knows and empty lines.
#[test]
fn the_lines_before_uciok_are_skipped() {
    let program = Program::new()
        .greeting(&["Scripted 1.0 by Nobody", ""])
        .saying(
            "uci",
            &[
                "id name Scripted 1.0",
                "id author Nobody",
                "",
                HASH,
                LIMIT_STRENGTH,
                "what is this line",
                "info string almost there",
                "   ",
                "uciok",
            ],
        );
    let _player = connect(&program, &[], DEPTH_5);
    assert_eq!(program.commands(), ["uci", "isready"]);
    assert!(
        program.unread().is_empty(),
        "not read: {:?}",
        program.unread()
    );
}

// 4. Nothing is sent after `uci` before `uciok` has been read: not the options, not `isready`,
//    also when an earlier line only talks about `uciok`.
#[test]
fn nothing_is_sent_after_uci_before_uciok_was_read() {
    let program = Program::new().saying(
        "uci",
        &[
            "id name Scripted 1.0",
            "info string uciok comes after the options",
            HASH,
            PONDER,
            "uciok",
        ],
    );
    let options = [
        option("Hash", OptionSetting::Spin(64)),
        option("Ponder", OptionSetting::Check(false)),
    ];
    let _player = connect(&program, &options, DEPTH_5);
    assert_eq!(program.written_when_read("uciok"), "uci\n");
    assert_eq!(
        program.commands(),
        [
            "uci",
            "setoption name Hash value 64",
            "setoption name Ponder value false",
            "isready",
        ]
    );
}

// 5. One `setoption` line per option, in the order the options were given (here not the
//    alphabetical one), after `uci` and before `isready`.
#[test]
fn the_options_are_set_in_the_order_given_before_isready() {
    let program = Program::new().announcing(&[HASH, ELO, LIMIT_STRENGTH, SYZYGY_PATH]);
    let options = [
        option("UCI_LimitStrength", OptionSetting::Check(true)),
        option("UCI_Elo", OptionSetting::Spin(1320)),
        text_option("SyzygyPath", "tables"),
        option("Hash", OptionSetting::Spin(64)),
    ];
    let _player = connect(&program, &options, DEPTH_5);
    assert_eq!(
        program.commands(),
        [
            "uci",
            "setoption name UCI_LimitStrength value true",
            "setoption name UCI_Elo value 1320",
            "setoption name SyzygyPath value tables",
            "setoption name Hash value 64",
            "isready",
        ]
    );
    assert!(
        program.unread().is_empty(),
        "not read: {:?}",
        program.unread()
    );
}

// 6. An on/off option is written `true` or `false`.
#[test]
fn an_on_off_value_is_written_true_or_false() {
    let program = Program::new().announcing(&[LIMIT_STRENGTH, PONDER]);
    let options = [
        option("Ponder", OptionSetting::Check(false)),
        option("UCI_LimitStrength", OptionSetting::Check(true)),
    ];
    let _player = connect(&program, &options, DEPTH_5);
    assert_eq!(
        program.commands()[1..3],
        [
            "setoption name Ponder value false",
            "setoption name UCI_LimitStrength value true",
        ]
    );
}

// 7. A number is written as the number: large, zero and below zero.
#[test]
fn a_number_value_is_written_as_the_number() {
    let program = Program::new().announcing(&[HASH, SKILL_LEVEL, CONTEMPT]);
    let options = [
        option("Hash", OptionSetting::Spin(1024)),
        option("Skill Level", OptionSetting::Spin(0)),
        option("Contempt", OptionSetting::Spin(-20)),
    ];
    let _player = connect(&program, &options, DEPTH_5);
    assert_eq!(
        program.commands()[1..4],
        [
            "setoption name Hash value 1024",
            "setoption name Skill Level value 0",
            "setoption name Contempt value -20",
        ]
    );
}

// 8. A name with spaces is sent whole.
#[test]
fn an_option_name_with_spaces_is_sent_whole() {
    let program = Program::new().announcing(&[HASH, SKILL_LEVEL]);
    let options = [option("Skill Level", OptionSetting::Spin(5))];
    let _player = connect(&program, &options, DEPTH_5);
    assert_eq!(
        program.commands(),
        ["uci", "setoption name Skill Level value 5", "isready"]
    );
}

// 9. Text is written as it is, spaces included.
#[test]
fn a_text_value_with_spaces_is_sent_as_it_is() {
    let program = Program::new().announcing(&[SYZYGY_PATH]);
    let options = [text_option("SyzygyPath", r"C:\Chess Tables\syzygy 5 men")];
    let _player = connect(&program, &options, DEPTH_5);
    assert_eq!(
        program.commands(),
        [
            "uci",
            r"setoption name SyzygyPath value C:\Chess Tables\syzygy 5 men",
            "isready",
        ]
    );
}

// 10. The player's name is the one it was given, whatever the program calls itself.
#[test]
fn the_name_is_the_one_given_not_the_programs_own() {
    let program = Program::new().saying(
        "uci",
        &["id name Scripted 1.0", "id author Nobody", "uciok"],
    );
    let player = connect(&program, &[], DEPTH_5);
    assert_eq!(player.name(), NAME);

    let other = Program::new();
    let player = UciPlayer::connect(
        "stockfish1320",
        &[],
        DEPTH_5,
        other.answers(),
        other.input(),
    );
    match player {
        Ok(player) => assert_eq!(player.name(), "stockfish1320"),
        Err(error) => panic!("starting must work, but: {error}"),
    }
}

// 11. A player that was connected, not started as a program, has no process id.
#[test]
fn a_connected_player_has_no_process_id() {
    let program = Program::new();
    let player = connect(&program, &[], DEPTH_5);
    assert_eq!(player.process_id(), None);
}

// ---------- starting goes wrong ----------

// 12. The program's output ends before `uciok`: starting is an error with the engine's name. It
//     ends without a line, right after `uci`, after its banner, and in the middle of its options.
#[test]
fn output_that_ends_before_uciok_is_an_error() {
    let cases = [
        ("it says nothing at all", Program::dead()),
        (
            "it ends when it gets uci",
            Program::new().ending_after("uci", &[]),
        ),
        (
            "it ends after its banner",
            Program::new()
                .greeting(&["Scripted 1.0 by Nobody"])
                .ending_after("uci", &[]),
        ),
        (
            "it ends in the middle of its options",
            Program::new().ending_after(
                "uci",
                &["id name Scripted 1.0", "id author Nobody", HASH, PONDER],
            ),
        ),
    ];
    for (case, program) in cases {
        let error = error_of(&program, &[]);
        assert_names_the_engine(&error, case);
    }
}

// 13. The program's output ends after `uciok` and before `readyok`: starting is an error with the
//     engine's name. With and without options, and with other lines where `readyok` should be.
#[test]
fn output_that_ends_before_readyok_is_an_error() {
    let hash = [option("Hash", OptionSetting::Spin(64))];
    let cases: [(&str, Program, &[(String, OptionSetting)]); 4] = [
        (
            "it ends right after uciok",
            Program::new().ending_after("uci", &["id name Scripted 1.0", "uciok"]),
            &[],
        ),
        (
            "it ends when it gets isready",
            Program::new().ending_after("isready", &[]),
            &[],
        ),
        (
            "it says something else and ends",
            Program::new().ending_after("isready", &["info string loading", ""]),
            &[],
        ),
        (
            "it ends after its option was set",
            Program::new()
                .announcing(&[HASH])
                .ending_after("isready", &[]),
            &hash,
        ),
    ];
    for (case, program, options) in cases {
        let error = error_of(&program, options);
        assert_names_the_engine(&error, case);
    }
}

// 14. An option the program did not announce is an error whose text names the option, with the
//     engine's name: the program announces no option at all, other options, or it is one of
//     several options that are set.
#[test]
fn an_option_the_program_did_not_announce_is_an_error_that_names_it() {
    let cases = [
        (
            Program::new(),
            vec![option("Hash", OptionSetting::Spin(64))],
            "Hash",
        ),
        (
            Program::new().announcing(&[HASH, PONDER]),
            vec![option("Skill Level", OptionSetting::Spin(5))],
            "Skill Level",
        ),
        (
            Program::new().announcing(&[HASH, PONDER]),
            vec![
                option("Hash", OptionSetting::Spin(64)),
                option("UCI_Elo", OptionSetting::Spin(1320)),
                option("Ponder", OptionSetting::Check(true)),
            ],
            "UCI_Elo",
        ),
        (
            Program::new().announcing(&[HASH]),
            vec![text_option("SyzygyPath", "tables")],
            "SyzygyPath",
        ),
    ];
    for (program, options, missing) in cases {
        let error = error_of(&program, &options);
        assert_names_the_engine(&error, missing);
        let text = error.to_string();
        assert!(
            text.contains(missing),
            "the error must name `{missing}`: {text}"
        );
    }
}

// 15. The name a program announces is everything between `name` and `type`: a part of an
//     announced name is not an announced option.
#[test]
fn a_part_of_an_announced_name_is_not_an_announced_option() {
    for part in ["Skill", "Level"] {
        let program = Program::new().announcing(&[HASH, SKILL_LEVEL]);
        let error = error_of(&program, &[option(part, OptionSetting::Spin(5))]);
        assert_names_the_engine(&error, part);
        let text = error.to_string();
        assert!(text.contains(part), "the error must name `{part}`: {text}");
    }
}

// ---------- the lines themselves ----------

// 16. Every command is one line ending in `\n`: a whole conversation, from starting to dropping
//     the player, byte for byte.
#[test]
fn every_command_is_one_line_ending_in_a_newline() {
    let program = Program::new().announcing(&[HASH]).playing(&["e2e4"]);
    let options = [option("Hash", OptionSetting::Spin(64))];
    let mut player = connect(&program, &options, DEPTH_5);
    player
        .new_game()
        .expect("the player is ready for a new game");
    let at = moment(START_FEN, &[]);
    assert_eq!(ask(&mut player, &at, None), Some(legal(&at.pos, "e2e4")));
    drop(player);
    assert_eq!(
        program.text(),
        "uci\n\
         setoption name Hash value 64\n\
         isready\n\
         ucinewgame\n\
         isready\n\
         position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1\n\
         go depth 5\n\
         quit\n"
    );
}

// 17. Answers that end in `\r\n`, some with spaces before it, are read like any other: starting,
//     an option the program announced, a new game and two moves, one of them a promotion whose
//     letter is the last thing on its line.
#[test]
fn answers_ending_in_crlf_and_spaces_are_read_the_same() {
    let program = Program::new()
        .line_ending("\r\n")
        .saying(
            "uci",
            &["id name Scripted 1.0", "", LIMIT_STRENGTH, "uciok  "],
        )
        .saying("isready", &["readyok "])
        .saying("go", &["info depth 1 pv e2e4  ", "bestmove e2e4  "])
        .saying("go", &["bestmove a7a8q"]);
    let options = [option("UCI_LimitStrength", OptionSetting::Check(true))];
    let mut player = connect(&program, &options, DEPTH_5);
    assert_eq!(
        program.commands(),
        [
            "uci",
            "setoption name UCI_LimitStrength value true",
            "isready",
        ]
    );

    player
        .new_game()
        .expect("the player is ready for a new game");
    let at = moment(START_FEN, &[]);
    assert_eq!(ask(&mut player, &at, None), Some(legal(&at.pos, "e2e4")));

    player
        .new_game()
        .expect("the player is ready for a new game");
    let at = moment(PAWN_ON_A7, &[]);
    assert_eq!(ask(&mut player, &at, None), Some(legal(&at.pos, "a7a8q")));
    assert!(
        program.unread().is_empty(),
        "not read: {:?}",
        program.unread()
    );
}

// ---------- a new game ----------

// 18. A new game sends `ucinewgame`, then `isready`, and reads the answer before it returns; the
//     next new game does it again.
#[test]
fn a_new_game_sends_ucinewgame_then_isready_and_reads_readyok() {
    let program = Program::new();
    let mut player = connect(&program, &[], DEPTH_5);
    player
        .new_game()
        .expect("the player is ready for a new game");
    assert_eq!(
        program.commands(),
        ["uci", "isready", "ucinewgame", "isready"]
    );
    assert!(
        program.unread().is_empty(),
        "not read: {:?}",
        program.unread()
    );

    player
        .new_game()
        .expect("the player is ready for a new game");
    assert_eq!(program.commands()[4..], ["ucinewgame", "isready"]);
    assert!(
        program.unread().is_empty(),
        "not read: {:?}",
        program.unread()
    );
}

// 19. A program that says other lines before its `readyok` of a new game: they are read with it,
//     and the move asked for next is the program's move.
#[test]
fn a_new_game_reads_up_to_readyok() {
    let program = Program::new()
        .saying("isready", &["readyok"])
        .saying("isready", &["info string clearing the hash", "", "readyok"])
        .playing(&["g1f3"]);
    let mut player = connect(&program, &[], DEPTH_5);
    player
        .new_game()
        .expect("the player is ready for a new game");
    assert!(
        program.unread().is_empty(),
        "not read: {:?}",
        program.unread()
    );
    let at = moment(START_FEN, &[]);
    assert_eq!(ask(&mut player, &at, None), Some(legal(&at.pos, "g1f3")));
}

// ---------- the position line ----------

// 20. A game without a move so far: the `position` line is the start position's FEN, without the
//     word `moves`, and the `go` line follows it.
#[test]
fn a_game_without_moves_so_far_has_no_moves_word() {
    let at = moment(START_FEN, &[]);
    let (answer, sent) = ask_once(&at, None, DEPTH_5, &["bestmove e2e4"]);
    assert_eq!(answer, Some(legal(&at.pos, "e2e4")));
    assert_eq!(
        sent,
        [
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "go depth 5",
        ]
    );
}

// 21. A game with moves so far: the FEN is still the start position's, and the moves follow it
//     as UCI text. Here Black is to move.
#[test]
fn the_moves_so_far_follow_the_start_position() {
    let at = moment(START_FEN, &["e2e4", "e7e5", "g1f3"]);
    let (answer, sent) = ask_once(&at, None, DEPTH_5, &["bestmove b8c6"]);
    assert_eq!(answer, Some(legal(&at.pos, "b8c6")));
    assert_eq!(
        sent,
        [
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 moves e2e4 \
             e7e5 g1f3",
            "go depth 5",
        ]
    );
}

// 22. Many moves, castling by both sides among them: every one is in the line, in order.
#[test]
fn a_long_game_so_far_is_sent_whole() {
    let at = moment(START_FEN, &LONG_LINE);
    let (answer, sent) = ask_once(&at, None, DEPTH_5, &["bestmove h2h3"]);
    assert_eq!(answer, Some(legal(&at.pos, "h2h3")));
    assert_eq!(
        sent,
        [
            format!("position fen {START_FEN} moves {}", LONG_LINE.join(" ")),
            "go depth 5".to_string(),
        ]
    );
    assert!(sent[0].contains(" e1g1 ") && sent[0].contains(" e8g8 "));
}

// 23. A start position that is not the normal one, with moves after it, one of them a promotion:
//     the FEN is the start's and the promotion has its letter.
#[test]
fn a_start_from_a_fen_with_moves_after_it() {
    let at = moment(PAWN_ON_A7, &["a7a8q", "e8e7"]);
    let (answer, sent) = ask_once(&at, None, DEPTH_5, &["bestmove e1e2"]);
    assert_eq!(answer, Some(legal(&at.pos, "e1e2")));
    assert_eq!(
        sent,
        [
            "position fen 4k3/P7/8/8/8/8/8/4K3 w - - 0 1 moves a7a8q e8e7",
            "go depth 5",
        ]
    );
}

// 24. A start position from a FEN with Black to move and no move so far.
#[test]
fn a_start_from_a_fen_with_black_to_move() {
    let at = moment(BLACK_MATES_IN_ONE, &[]);
    let (answer, sent) = ask_once(&at, None, DEPTH_5, &["bestmove a8a1"]);
    assert_eq!(answer, Some(legal(&at.pos, "a8a1")));
    assert_eq!(
        sent,
        [
            "position fen r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1",
            "go depth 5",
        ]
    );
}

// 25. Every move of the same game sends the whole, longer list again: a full `position` line
//     before every `go`, and nothing else.
#[test]
fn every_move_of_a_game_sends_the_whole_list_again() {
    let program = Program::new().playing(&["e2e4", "g1f3", "f1c4"]);
    let mut player = connect(&program, &[], DEPTH_5);
    player
        .new_game()
        .expect("the player is ready for a new game");
    let before = program.commands().len();

    let so_far: [&[&str]; 3] = [&[], &["e2e4", "e7e5"], &["e2e4", "e7e5", "g1f3", "b8c6"]];
    for (moves, answer) in so_far.into_iter().zip(["e2e4", "g1f3", "f1c4"]) {
        let at = moment(START_FEN, moves);
        assert_eq!(ask(&mut player, &at, None), Some(legal(&at.pos, answer)));
    }
    assert_eq!(
        program.commands()[before..],
        [
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "go depth 5",
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 moves e2e4 \
             e7e5",
            "go depth 5",
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 moves e2e4 \
             e7e5 g1f3 b8c6",
            "go depth 5",
        ]
    );
}

// 26. Two games in a row with the same player: the second game's `position` lines are about the
//     second game only.
#[test]
fn a_second_game_sends_its_own_start_and_moves() {
    let program = Program::new().playing(&["g1f3", "a8a1"]);
    let mut player = connect(&program, &[], DEPTH_5);

    player
        .new_game()
        .expect("the player is ready for a new game");
    let first = moment(START_FEN, &["e2e4", "e7e5"]);
    assert_eq!(
        ask(&mut player, &first, None),
        Some(legal(&first.pos, "g1f3"))
    );

    player
        .new_game()
        .expect("the player is ready for a new game");
    let second = moment(BLACK_MATES_IN_ONE, &[]);
    assert_eq!(
        ask(&mut player, &second, None),
        Some(legal(&second.pos, "a8a1"))
    );

    assert_eq!(
        program.commands()[2..],
        [
            "ucinewgame",
            "isready",
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 moves e2e4 \
             e7e5",
            "go depth 5",
            "ucinewgame",
            "isready",
            "position fen r3k3/8/8/8/8/8/5PPP/6K1 b - - 0 1",
            "go depth 5",
        ]
    );
}

// ---------- the go line ----------

// 27. Without a clock, one limit alone is the only part of the `go` line.
#[test]
fn one_limit_alone_is_the_only_part_of_the_go_line() {
    assert_eq!(go_line(None, limits(Some(5), None, None)), "go depth 5");
    assert_eq!(
        go_line(None, limits(None, Some(20_000), None)),
        "go nodes 20000"
    );
    assert_eq!(
        go_line(None, limits(None, None, Some(250))),
        "go movetime 250"
    );
    assert_eq!(go_line(None, SearchLimits::default()), "go movetime 1000");
}

// 28. Several limits come in the order depth, nodes, movetime, each only when it is set.
#[test]
fn several_limits_come_in_the_order_depth_nodes_movetime() {
    assert_eq!(
        go_line(None, limits(Some(5), Some(20_000), None)),
        "go depth 5 nodes 20000"
    );
    assert_eq!(
        go_line(None, limits(Some(5), None, Some(250))),
        "go depth 5 movetime 250"
    );
    assert_eq!(
        go_line(None, limits(None, Some(20_000), Some(250))),
        "go nodes 20000 movetime 250"
    );
    assert_eq!(
        go_line(None, limits(Some(12), Some(3_000_000_000), Some(90_000))),
        "go depth 12 nodes 3000000000 movetime 90000"
    );
}

// 29. No clock and no limit at all: one second for the move.
#[test]
fn no_clock_and_no_limit_is_one_second_for_the_move() {
    assert_eq!(go_line(None, limits(None, None, None)), "go movetime 1000");
}

// 30. A clock and no limit: the four parts of the clock, White's time, Black's time, White's
//     increment, Black's increment, and nothing else.
#[test]
fn a_clock_without_limits_is_the_four_clock_parts() {
    assert_eq!(
        go_line(
            Some(clock_ms(120_000, 119_000, 1_000, 1_000)),
            limits(None, None, None)
        ),
        "go wtime 120000 btime 119000 winc 1000 binc 1000"
    );
    assert_eq!(
        go_line(
            Some(clock_ms(7_200_000, 45, 30_000, 2)),
            limits(None, None, None)
        ),
        "go wtime 7200000 btime 45 winc 30000 binc 2"
    );
}

// 31. A clock and limits: the clock's parts come first, then the limits that are set.
#[test]
fn the_clock_comes_before_the_limits() {
    let clock = Some(clock_ms(120_000, 119_000, 1_000, 1_000));
    assert_eq!(
        go_line(clock, limits(Some(5), None, None)),
        "go wtime 120000 btime 119000 winc 1000 binc 1000 depth 5"
    );
    assert_eq!(
        go_line(clock, limits(None, Some(20_000), None)),
        "go wtime 120000 btime 119000 winc 1000 binc 1000 nodes 20000"
    );
    assert_eq!(
        go_line(clock, limits(None, None, Some(250))),
        "go wtime 120000 btime 119000 winc 1000 binc 1000 movetime 250"
    );
    assert_eq!(
        go_line(clock, limits(Some(5), Some(20_000), Some(250))),
        "go wtime 120000 btime 119000 winc 1000 binc 1000 depth 5 nodes 20000 movetime 250"
    );
}

// 32. Times are whole milliseconds, rounded down: 1500.9 ms is `1500`, 999.999999 ms is `999`,
//     0.4 ms is `0`, and a time limit of 250.9 ms is `movetime 250`.
#[test]
fn times_are_whole_milliseconds_rounded_down() {
    let clock = Clock::new(
        Duration::from_micros(1_500_900),
        Duration::from_nanos(999_999_999),
        Duration::from_micros(400),
        Duration::from_micros(2_000_500),
    );
    assert_eq!(
        go_line(Some(clock), limits(None, None, None)),
        "go wtime 1500 btime 999 winc 0 binc 2000"
    );
    let time_limit = SearchLimits {
        depth: None,
        nodes: None,
        time: Some(Duration::from_micros(250_900)),
    };
    assert_eq!(go_line(None, time_limit), "go movetime 250");
    assert_eq!(
        go_line(Some(clock), time_limit),
        "go wtime 1500 btime 999 winc 0 binc 2000 movetime 250"
    );
}

// 33. A clock at zero is sent as `0`: a side without time left, and no increments.
#[test]
fn a_clock_at_zero_is_sent_as_zero() {
    // White is asked without time left: only the line it sends is checked here, since there is
    // no time to wait for the answer
    let at = moment(START_FEN, &[]);
    let (_, sent) = ask_once(
        &at,
        Some(clock_ms(0, 5_000, 0, 0)),
        limits(None, None, None),
        &["bestmove e2e4"],
    );
    assert_eq!(
        sent.last().map(String::as_str),
        Some("go wtime 0 btime 5000 winc 0 binc 0")
    );
    assert_eq!(
        go_line(Some(clock_ms(5_000, 0, 0, 0)), limits(Some(3), None, None)),
        "go wtime 5000 btime 0 winc 0 binc 0 depth 3"
    );
}

// 34. With Black to move the `go` line is the same: White's clock is still `wtime` and `winc`,
//     Black's `btime` and `binc`.
#[test]
fn the_go_line_is_the_same_with_black_to_move() {
    let at = moment(START_FEN, &["e2e4"]);
    let clock = Some(clock_ms(120_000, 119_000, 1_000, 2_000));
    let (answer, sent) = ask_once(&at, clock, DEPTH_5, &["bestmove e7e5"]);
    assert_eq!(answer, Some(legal(&at.pos, "e7e5")));
    assert_eq!(
        sent,
        [
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 moves e2e4",
            "go wtime 120000 btime 119000 winc 1000 binc 2000 depth 5",
        ]
    );
}

// ---------- the answer ----------

// 35. Everything the program says before `bestmove` is skipped: `info` lines (also one whose
//     line shows another move, and one that only talks about a bestmove), lines nobody knows and
//     empty lines.
#[test]
fn the_lines_before_bestmove_are_skipped() {
    let at = moment(START_FEN, &[]);
    let (answer, _) = ask_once(
        &at,
        None,
        DEPTH_5,
        &[
            "info depth 1 score cp 20 nodes 20 pv d2d4",
            "info depth 2 score cp 0 nodes 420 pv d2d4 d7d5",
            "",
            "info string the bestmove comes soon",
            "what is this line",
            "   ",
            "info depth 3 score cp 15 nodes 9000 pv e2e4 e7e5 g1f3",
            "bestmove e2e4",
        ],
    );
    assert_eq!(answer, Some(legal(&at.pos, "e2e4")));
}

// 36. The move the program would ponder on is not the answer.
#[test]
fn the_ponder_move_is_not_the_answer() {
    let at = moment(START_FEN, &[]);
    let (answer, _) = ask_once(&at, None, DEPTH_5, &["bestmove e2e4 ponder e7e5"]);
    assert_eq!(answer, Some(legal(&at.pos, "e2e4")));

    let at = moment(START_FEN, &["e2e4"]);
    let (answer, _) = ask_once(&at, None, DEPTH_5, &["bestmove g8f6 ponder e4e5"]);
    assert_eq!(answer, Some(legal(&at.pos, "g8f6")));
}

// 37. The move the player gives is the legal move of the position with the program's text, of
//     the right kind, so the game loop accepts it: promotions to every piece, a promotion that
//     takes, castling to both sides by both colors, en passant by both colors, double and single
//     pawn pushes, a capture and a quiet move.
#[test]
fn the_answer_is_the_legal_move_with_that_text() {
    // what it is, the start position, the moves played from it, the program's answer, its kind
    let cases: [(&str, &str, &[&str], &str, u8); 19] = [
        ("a queen", PAWN_ON_A7, &[], "a7a8q", QUEEN_PROMOTION),
        ("a rook", PAWN_ON_A7, &[], "a7a8r", ROOK_PROMOTION),
        ("a bishop", PAWN_ON_A7, &[], "a7a8b", BISHOP_PROMOTION),
        ("a knight", PAWN_ON_A7, &[], "a7a8n", KNIGHT_PROMOTION),
        (
            "a promotion that takes",
            PAWN_ON_A7_ROOK_ON_B8,
            &[],
            "a7b8q",
            QUEEN_PROMOTION_CAPTURE,
        ),
        (
            "Black's promotion",
            BLACK_PAWN_ON_A2,
            &[],
            "a2a1q",
            QUEEN_PROMOTION,
        ),
        (
            "White castles king-side",
            WHITE_CAN_CASTLE,
            &[],
            "e1g1",
            KING_CASTLE,
        ),
        (
            "White castles queen-side",
            WHITE_CAN_CASTLE,
            &[],
            "e1c1",
            QUEEN_CASTLE,
        ),
        (
            "Black castles king-side",
            BLACK_CAN_CASTLE,
            &[],
            "e8g8",
            KING_CASTLE,
        ),
        (
            "Black castles queen-side",
            BLACK_CAN_CASTLE,
            &[],
            "e8c8",
            QUEEN_CASTLE,
        ),
        (
            "White takes en passant",
            BEFORE_BLACKS_DOUBLE_PUSH,
            &["d7d5"],
            "e5d6",
            EN_PASSANT,
        ),
        (
            "Black takes en passant",
            BEFORE_WHITES_DOUBLE_PUSH,
            &["e2e4"],
            "d4e3",
            EN_PASSANT,
        ),
        (
            "en passant on the square a FEN names",
            EN_PASSANT_IN_THE_FEN,
            &[],
            "e5d6",
            EN_PASSANT,
        ),
        (
            "White's double pawn push",
            START_FEN,
            &[],
            "e2e4",
            DOUBLE_PAWN_PUSH,
        ),
        (
            "Black's double pawn push",
            START_FEN,
            &["e2e4"],
            "e7e5",
            DOUBLE_PAWN_PUSH,
        ),
        ("a single pawn push", START_FEN, &[], "e2e3", QUIET),
        ("a capture", START_FEN, &["e2e4", "d7d5"], "e4d5", CAPTURE),
        ("a quiet move", START_FEN, &[], "g1f3", QUIET),
        (
            "a king's quiet move from its first square",
            WHITE_CAN_CASTLE,
            &[],
            "e1f1",
            QUIET,
        ),
    ];
    for (what, fen, moves, text, kind) in cases {
        let at = moment(fen, moves);
        let expected = legal(&at.pos, text);
        assert_eq!(expected.flag(), kind, "{what}: the test's own position");

        let (answer, _) = ask_once(&at, None, DEPTH_5, &[&format!("bestmove {text}")]);
        assert_eq!(answer, Some(expected), "{what}");
    }
}

// 38. `bestmove (none)` and `bestmove 0000` are no move.
#[test]
fn none_and_0000_are_no_move() {
    let at = moment(START_FEN, &[]);
    for reply in ["bestmove (none)", "bestmove 0000"] {
        let (answer, sent) = ask_once(&at, None, DEPTH_5, &["info depth 0", reply]);
        assert_eq!(answer, None, "{reply}");
        assert_eq!(sent.len(), 2, "{reply}: {sent:?}");
    }
}

// ---------- a whole game ----------

// 39. Two programs play a game through the game loop, from an opening with moves and with clocks:
//     each gets a new game, then the whole game so far before each of its moves, and its own
//     limits after the clocks. The loop accepts their moves, and the mate ends the game.
#[test]
fn two_programs_play_a_game_through_the_game_loop() {
    let start = position(START_FEN);
    let first = legal(&start, "f2f3");
    let mut after_first = start.clone();
    after_first.make_move(first);
    let second = legal(&after_first, "e7e5");
    let opening = Opening::new(start, vec![first, second]);

    let white_program = Program::new().playing(&["g2g4"]);
    let black_program = Program::new().playing(&["d8h4"]);
    let white = UciPlayer::connect(
        "ivory",
        &[],
        limits(Some(1), None, None),
        white_program.answers(),
        white_program.input(),
    );
    let black = UciPlayer::connect(
        "ebony",
        &[],
        limits(None, Some(500), None),
        black_program.answers(),
        black_program.input(),
    );
    let (Ok(mut white), Ok(mut black)) = (white, black) else {
        panic!("starting both players must work");
    };

    let time_control = TimeControl::new(
        SideTime::new(Duration::from_secs(60), Duration::from_secs(1)),
        SideTime::new(Duration::from_secs(30), Duration::from_secs(2)),
        Duration::ZERO,
    );
    let mut store = MemoryStore::default();
    let record = play_game(
        &mut white,
        &mut black,
        &opening,
        Some(time_control),
        &mut store,
    )
    .expect("the game must end with a record");

    assert_eq!(record.white(), "ivory");
    assert_eq!(record.black(), "ebony");
    assert_eq!(record.result(), GameResult::BlackWins);
    assert_eq!(record.reason(), Reason::Checkmate);
    let played: Vec<Move> = record.moves().iter().map(|played| played.mv()).collect();
    assert_eq!(texts(&played), ["g2g4", "d8h4"]);
    assert_eq!(store.saved.len(), 1);

    // White is asked first, with both clocks still full
    assert_eq!(
        white_program.commands(),
        [
            "uci",
            "isready",
            "ucinewgame",
            "isready",
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 moves f2f3 \
             e7e5",
            "go wtime 60000 btime 30000 winc 1000 binc 2000 depth 1",
        ]
    );
    // Black's own clock is still full; White's has changed by its move
    let black_commands = black_program.commands();
    assert_eq!(black_commands.len(), 6, "{black_commands:?}");
    assert_eq!(
        black_commands[..5],
        [
            "uci",
            "isready",
            "ucinewgame",
            "isready",
            "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 moves f2f3 \
             e7e5 g2g4",
        ]
    );
    let go = &black_commands[5];
    assert!(go.starts_with("go wtime "), "{go}");
    assert!(
        go.ends_with(" btime 30000 winc 1000 binc 2000 nodes 500"),
        "{go}"
    );
}

// ---------- the end ----------

// 40. Dropping the player sends `quit`, and not before: right after starting.
#[test]
fn dropping_the_player_sends_quit() {
    let program = Program::new();
    let player = connect(&program, &[], DEPTH_5);
    assert_eq!(program.commands(), ["uci", "isready"]);
    drop(player);
    assert_eq!(program.commands(), ["uci", "isready", "quit"]);
}

// 41. Dropping the player after a game sends `quit` too, as the last command.
#[test]
fn dropping_the_player_after_a_game_sends_quit_last() {
    let program = Program::new().playing(&["e2e4", "g1f3"]);
    let mut player = connect(&program, &[], DEPTH_5);
    player
        .new_game()
        .expect("the player is ready for a new game");
    for (moves, answer) in [(&[][..], "e2e4"), (&["e2e4", "e7e5"][..], "g1f3")] {
        let at = moment(START_FEN, moves);
        assert_eq!(ask(&mut player, &at, None), Some(legal(&at.pos, answer)));
    }
    let before = program.commands();
    assert!(!before.contains(&"quit".to_string()), "{before:?}");

    drop(player);
    let after = program.commands();
    assert_eq!(after.len(), before.len() + 1, "{after:?}");
    assert_eq!(after.last().map(String::as_str), Some("quit"));
}
