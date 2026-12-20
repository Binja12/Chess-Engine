//! # A started program that hangs or dies is ended (arena, Jira B3: `UciPlayer::start_within`)
//!
//! **What is tested.** `UciPlayer::start_within(name, config, limits, ready_time)` and the
//! `Player` it gives, with real processes that do not behave.
//! - a program that never answers `uci` and ignores its input: starting is an error with the
//!   engine's name, not before the ready time has passed and soon after it; the program runs
//!   while starting waits, and its process has ended when starting has returned;
//! - the same for a program that only reads its input, and for one that answers `uci` and never
//!   `isready`;
//! - a program that starts well and never answers `go`, `quit` or the closing of its input: with
//!   a clock it is no move when the mover's clock is at zero, the player is gone afterwards (no
//!   move at once, no new game), dropping it returns soon, and its process has ended after that;
//! - through `play_game` against our own `uci ab`, that program loses by `Reason::Timeout`, and
//!   both processes have ended after the players are dropped;
//! - a program whose process ends when it gets `go`: no move, the player is gone, and through
//!   `play_game` against our own `uci ab` it loses by `Reason::NoMove` and gives no second game
//!   (`GameError::NotReady` with its name, not saved).
//!
//! **The programs that do not behave.** They are this test program itself, started again with
//! arguments that make it run `stand_in_program` and nothing else: that function is listed as an
//! ignored test, and is the program that hangs or dies, in the way its `mode=` argument says. A
//! stand-in that was given a `pidfile=` argument writes its process id to that file as it starts:
//! that is how a test finds the process of a program that failed to start, for which there is no
//! player to ask. A stand-in that nobody ends lives for `STAND_IN_LIFETIME`.
//!
//! **Our own binary.** `CARGO_BIN_EXE_uci` does not exist in this crate, so the first test that
//! needs the `uci` binary builds it (`cargo build -p uci`, with the cargo that runs the tests)
//! and takes it from the nearest folder above the running test program that has it.
//!
//! **No test hangs.** Everything that waits for a process runs on another thread, and the test
//! fails when it is not done after `TIMEOUT`.
//!
//! Run only these tests with `cargo test -p arena --test uci_player_failure_process_tests`.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use arena::config::ArenaConfig;
use arena::engines::RegistryError;
use arena::game::{Clock, GameError, Player, SideTime, TimeControl, play_game};
use arena::openings::Opening;
use arena::store::{GameRecord, GameResult, Reason, Store, StoreError};
use arena::uci_player::UciPlayer;
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_api::SearchLimits;

/// How long a test waits for programs to start, answer and end before it fails.
const TIMEOUT: Duration = Duration::from_secs(40);

/// How long after its set time something may still happen, on a machine that is busy.
const SOON: Duration = Duration::from_secs(3);

/// How long dropping a player may take.
const DROPPED_SOON: Duration = Duration::from_secs(5);

/// How long the system's process list may still show a process after it was ended.
const GRACE: Duration = Duration::from_secs(3);

/// The ready time of the tests in which the program answers everything before a game at once.
const PATIENT: Duration = Duration::from_secs(10);

/// A time on a clock that no test waits for.
const FAR: Duration = Duration::from_secs(120);

/// How long a stand-in program lives when nobody ends it.
const STAND_IN_LIFETIME: Duration = Duration::from_secs(30);

/// A depth limit of 1 and no other limit.
const DEPTH_1: SearchLimits = SearchLimits {
    depth: Some(1),
    nodes: None,
    time: None,
};

/// `count` milliseconds.
fn ms(count: u64) -> Duration {
    Duration::from_millis(count)
}

// ---------- the stand-in program ----------

/// The value of this process's command line argument that starts with `key` (`mode=`), if it has
/// one.
fn argument(key: &str) -> Option<String> {
    std::env::args().find_map(|argument| argument.strip_prefix(key).map(str::to_string))
}

/// Not a test: the program the tests of this file start as an outside UCI program. Without a
/// `mode=` argument (when somebody runs the ignored tests) it does nothing. With one it is a
/// program that does not behave:
/// - `mode=silent`: says nothing and does not read its input;
/// - `mode=listens`: reads its input, says nothing, and ends when its input is closed;
/// - `mode=no-readyok`: answers `uci`, and nothing else;
/// - `mode=no-move`: answers `uci` and `isready`, and nothing else;
/// - `mode=dies-thinking`: answers `uci` and `isready`, and its process ends when it gets `go`.
///
/// Except for `listens`, it does not end at `quit` or when its input is closed: it lives until
/// somebody ends it, or until `STAND_IN_LIFETIME` is over.
#[test]
#[ignore = "not a test: the outside program that the tests of this file start"]
fn stand_in_program() {
    let Some(mode) = argument("mode=") else {
        return;
    };
    let born = Instant::now();
    if let Some(file) = argument("pidfile=") {
        std::fs::write(&file, std::process::id().to_string())
            .unwrap_or_else(|error| panic!("{file} cannot be written: {error}"));
    }
    match mode.as_str() {
        "silent" => {}
        "listens" => {
            for line in io::stdin().lock().lines() {
                if line.is_err() {
                    break;
                }
            }
            return;
        }
        "no-readyok" => answer_commands(&["uci"], false),
        "no-move" => answer_commands(&["uci", "isready"], false),
        "dies-thinking" => answer_commands(&["uci", "isready"], true),
        other => panic!("the stand-in program has no mode {other:?}"),
    }
    thread::sleep(STAND_IN_LIFETIME.saturating_sub(born.elapsed()));
}

/// The stand-in program's conversation: reads commands until its input is closed and answers the
/// ones in `answered` (`uci` with `uciok`, `isready` with `readyok`). Every other command gets no
/// answer, `quit` too. With `dies_at_go` the whole process ends when `go` comes.
fn answer_commands(answered: &[&str], dies_at_go: bool) {
    let mut output = io::stdout();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else {
            return;
        };
        let command = line.split_whitespace().next().unwrap_or("");
        if command == "go" && dies_at_go {
            std::process::exit(3);
        }
        if !answered.contains(&command) {
            continue;
        }
        let answer = match command {
            "uci" => "id name Stand-in\nuciok\n",
            "isready" => "readyok\n",
            _ => continue,
        };
        // a reader that is gone is no reason to stop: this program does not end by itself
        let _ = output.write_all(answer.as_bytes());
        let _ = output.flush();
    }
}

/// The arguments that make this test program run as the stand-in program in `mode`, writing its
/// process id to `pid_file` when one is given.
fn stand_in_arguments(mode: &str, pid_file: Option<&Path>) -> Vec<String> {
    let mut arguments = vec![
        "--ignored".to_string(),
        "--exact".to_string(),
        "stand_in_program".to_string(),
        format!("mode={mode}"),
    ];
    if let Some(file) = pid_file {
        let file = file.to_str().expect("the file's path is text");
        arguments.push(format!("pidfile={file}"));
    }
    arguments
}

/// A file a stand-in program writes its process id to. The file is removed when the test is over.
struct PidFile {
    path: PathBuf,
}

impl PidFile {
    /// A file that does not exist yet, for the test called `test`.
    fn new(test: &str) -> PidFile {
        let name = format!("arena-stand-in-{}-{test}.pid", std::process::id());
        let path = std::env::temp_dir().join(name);
        // a file left by an earlier run would be read as this run's
        let _ = std::fs::remove_file(&path);
        PidFile { path }
    }

    /// Where the file is.
    fn path(&self) -> &Path {
        &self.path
    }

    /// The process id the stand-in program wrote. Waits for it while the program starts; fails
    /// when it is not there after `SOON`.
    fn process_id(&self) -> u32 {
        let deadline = Instant::now() + SOON;
        loop {
            let written = std::fs::read_to_string(&self.path).unwrap_or_default();
            if let Ok(process_id) = written.trim().parse() {
                return process_id;
            }
            assert!(
                Instant::now() < deadline,
                "the stand-in program did not write its process id to {}",
                self.path.display()
            );
            thread::sleep(ms(10));
        }
    }
}

impl Drop for PidFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

// ---------- our own binary, the config and starting ----------

/// The `uci` binary of this workspace, built once per test run with the cargo that runs the
/// tests. It is taken from the nearest folder above the running test program that has it: the
/// test program runs from somewhere inside `target/debug`, where cargo puts the binaries.
fn uci_binary() -> &'static Path {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the arena crate is inside the workspace");
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "-p", "uci"]).current_dir(workspace);
        // the binary must come from the same kind of build as the tests
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let built = build.output().expect("cargo can be started");
        assert!(
            built.status.success(),
            "`cargo build -p uci` failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );

        let file_name = format!("uci{}", std::env::consts::EXE_SUFFIX);
        let test_program = std::env::current_exe().expect("the running test program has a path");
        test_program
            .ancestors()
            .map(|folder| folder.join(&file_name))
            .find(|binary| binary.is_file())
            .unwrap_or_else(|| {
                panic!(
                    "no {file_name} in a folder above {}",
                    test_program.display()
                )
            })
    })
}

/// `text` as a TOML literal string: nothing in it is read as an escape, so a Windows path stays
/// as it is.
fn toml_literal(text: &str) -> String {
    assert!(
        !text.contains('\''),
        "the text must fit in a TOML literal string: {text}"
    );
    format!("'{text}'")
}

/// The text of a config file with one engine called `name`: `program` started with `arguments`,
/// without options.
fn config_text(name: &str, program: &Path, arguments: &[String]) -> String {
    let program = toml_literal(program.to_str().expect("the program's path is text"));
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| toml_literal(argument))
        .collect();
    format!(
        "[arena]\n\
         parallel_games = 1\n\
         storage = \"results\"\n\
         rating = \"elo\"\n\
         \n\
         [openings]\n\
         file = \"openings/8moves_v3.pgn\"\n\
         \n\
         [engines.{name}]\n\
         program = {program}\n\
         args = [{}]\n",
        arguments.join(", ")
    )
}

/// The answer of `UciPlayer::start_within` for the engine called `name` of a config in which it
/// is `program` started with `arguments`, with a depth limit of 1 and `ready_time`.
fn start(
    name: &str,
    program: &Path,
    arguments: &[String],
    ready_time: Duration,
) -> Result<UciPlayer, RegistryError> {
    let text = config_text(name, program, arguments);
    let config = ArenaConfig::from_toml(&text)
        .unwrap_or_else(|error| panic!("the test's config must be accepted, but: {error}\n{text}"));
    let engine = config
        .engine(name)
        .expect("the config has the engine it was written with");
    UciPlayer::start_within(name, engine, DEPTH_1, ready_time)
}

/// The answer of starting the stand-in program in `mode` as the engine called `name`, with
/// `ready_time`. The program writes its process id to `pid_file` when one is given.
fn start_stand_in(
    name: &str,
    mode: &str,
    pid_file: Option<&Path>,
    ready_time: Duration,
) -> Result<UciPlayer, RegistryError> {
    let this_program = std::env::current_exe().expect("the running test program has a path");
    start(
        name,
        &this_program,
        &stand_in_arguments(mode, pid_file),
        ready_time,
    )
}

/// The player called `name` that is the stand-in program in `mode`, which answers everything
/// before a game. Panics when starting is an error.
fn stand_in_player(name: &str, mode: &str) -> UciPlayer {
    start_stand_in(name, mode, None, PATIENT)
        .unwrap_or_else(|error| panic!("starting the stand-in program must work, but: {error}"))
}

/// The player called `name` that is our `uci` binary started as `uci ab`. Panics when starting is
/// an error.
fn engine_a_player(name: &str) -> UciPlayer {
    start(name, uci_binary(), &["ab".to_string()], PATIENT)
        .unwrap_or_else(|error| panic!("starting the uci binary must work, but: {error}"))
}

/// Starts the stand-in program in `mode` as the engine called `name` with `ready_time`, which
/// must be an error. Gives the error and how long starting took.
fn failed_start(
    name: &str,
    mode: &str,
    pid_file: &PidFile,
    ready_time: Duration,
) -> (RegistryError, Duration) {
    let (started, took) = timed(|| start_stand_in(name, mode, Some(pid_file.path()), ready_time));
    match started {
        Ok(_) => panic!("starting {name} must be an error, but it worked after {took:?}"),
        Err(error) => (error, took),
    }
}

// ---------- waiting, and looking for a process ----------

/// Runs `work` on another thread and gives its result. Fails when it is not done after
/// `TIMEOUT`, so a program that does not answer or does not end fails the test instead of
/// hanging it.
fn within_the_timeout<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(work());
    });
    match receiver.recv_timeout(TIMEOUT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => panic!("not done within {TIMEOUT:?}"),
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

/// True while the system's process list shows a running process with this id.
#[cfg(windows)]
fn is_running(process_id: u32) -> bool {
    let listed = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {process_id}"), "/FO", "CSV", "/NH"])
        .output()
        .expect("tasklist can be started");
    // one line per process: "uci.exe","1234","Console","1","5,000 K"
    String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{process_id}\""))
}

/// True while the system's process list shows a running process with this id.
#[cfg(not(windows))]
fn is_running(process_id: u32) -> bool {
    let listed = Command::new("ps")
        .args(["-o", "stat=", "-p", &process_id.to_string()])
        .output()
        .expect("ps can be started");
    // a process that has ended and was not collected yet is still listed, as `Z`
    let state = String::from_utf8_lossy(&listed.stdout).trim().to_string();
    !state.is_empty() && !state.starts_with('Z')
}

/// Checks that the process with this id has ended, giving the system's process list `GRACE` to
/// stop showing it.
fn assert_has_ended(process_id: u32) {
    let deadline = Instant::now() + GRACE;
    while is_running(process_id) {
        assert!(
            Instant::now() < deadline,
            "the process {process_id} still runs {GRACE:?} after it had to be ended"
        );
        thread::sleep(ms(20));
    }
}

/// The process id of a started player, whose process must be running.
fn running_process_of(player: &UciPlayer) -> u32 {
    let process_id = player
        .process_id()
        .expect("a started player has a process id");
    assert!(
        is_running(process_id),
        "the process {process_id} must run while its player lives"
    );
    process_id
}

// ---------- positions, clocks and games ----------

/// The position of `fen`.
fn position(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|error| panic!("{fen} must be a position: {error}"))
}

/// Asks `player` for White's first move of a game from the start position, told `clock`.
fn ask_for_the_first_move(player: &mut UciPlayer, clock: Option<Clock>) -> Option<Move> {
    let start = position(START_FEN);
    player.next_move(&start, &start, &[], clock)
}

/// The clock where White has `white` left and Black `black`, without increments.
fn clock(white: Duration, black: Duration) -> Clock {
    Clock::new(white, black, Duration::ZERO, Duration::ZERO)
}

/// The opening without moves from the normal start position.
fn from_start() -> Opening {
    Opening::new(position(START_FEN), Vec::new())
}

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

/// Checks that `player` is gone: asked again with a lot of time on the clock it gives no move at
/// once, and it is not ready for a new game.
fn assert_gone(player: &mut UciPlayer) {
    let (answer, took) = timed(|| ask_for_the_first_move(player, Some(clock(FAR, FAR))));
    assert_eq!(answer, None, "asked again");
    assert!(took <= SOON, "asked again: {took:?}");
    let ready = player.new_game();
    assert!(ready.is_err(), "a new game, but {ready:?}");
}

/// Drops `player`, which must return soon, and checks that its process has ended.
fn assert_dropping_ends(player: UciPlayer, process_id: u32) {
    let ((), took) = timed(|| drop(player));
    assert!(took <= DROPPED_SOON, "dropping the player took {took:?}");
    assert_has_ended(process_id);
}

// ---------- a program that does not start up ----------

// 1. A program that says nothing and does not read its input: starting is an error with the
//    engine's name, not before the ready time has passed and soon after it. The program runs
//    while starting waits for it, and its process has ended when starting has returned.
#[test]
fn a_program_that_never_answers_is_an_error_and_is_ended() {
    within_the_timeout(|| {
        let pid_file = PidFile::new("never-answers");
        let ready_time = Duration::from_secs(2);
        let path = pid_file.path().to_path_buf();
        let starting = thread::spawn(move || {
            timed(|| {
                // a player that was started after all is dropped here
                start_stand_in("mute", "silent", Some(&path), ready_time).map(|_player| ())
            })
        });

        let process_id = pid_file.process_id();
        assert!(
            is_running(process_id),
            "the program must run while starting waits for its answer"
        );

        let (started, took) = starting.join().expect("starting must not panic");
        let error = started.expect_err("starting a program that never answers must be an error");
        assert_eq!(error.name(), "mute");
        assert!(error.to_string().starts_with("engine mute: "), "{error}");
        assert_waited(took, ready_time, "the wait for uciok");
        assert_has_ended(process_id);
    });
}

// 2. A program that reads its input and says nothing: starting is an error after the ready time,
//    and its process has ended when starting has returned.
#[test]
fn a_program_that_only_listens_is_an_error_and_is_ended() {
    within_the_timeout(|| {
        let pid_file = PidFile::new("only-listens");
        let (error, took) = failed_start("listener", "listens", &pid_file, ms(1000));
        assert_eq!(error.name(), "listener");
        assert_waited(took, ms(1000), "the wait for uciok");
        assert_has_ended(pid_file.process_id());
    });
}

// 3. A program that answers `uci` and never `isready`, and that does not end by itself: starting
//    is an error after the ready time, and its process has ended when starting has returned.
#[test]
fn a_program_without_readyok_is_an_error_and_is_ended() {
    within_the_timeout(|| {
        let pid_file = PidFile::new("no-readyok");
        let (error, took) = failed_start("half-ready", "no-readyok", &pid_file, ms(1000));
        assert_eq!(error.name(), "half-ready");
        assert_waited(took, ms(1000), "the wait for readyok");
        assert_has_ended(pid_file.process_id());
    });
}

// ---------- a program that does not answer in a game ----------

// 4. A program that starts well and then answers neither `go` nor `quit`, and does not end when
//    its input is closed. With a clock it is no move when the mover's clock is at zero; the
//    player is gone after that; dropping it returns soon, and its process has ended then.
#[test]
fn a_program_that_did_not_answer_in_time_is_ended_when_its_player_is_dropped() {
    within_the_timeout(|| {
        let mut player = stand_in_player("stubborn", "no-move");
        assert_eq!(player.name(), "stubborn");
        let process_id = running_process_of(&player);
        assert_eq!(player.new_game(), Ok(()));

        let (answer, took) =
            timed(|| ask_for_the_first_move(&mut player, Some(clock(ms(300), FAR))));
        assert_eq!(answer, None);
        assert_waited(took, ms(300), "White's clock of 300 ms");

        assert_gone(&mut player);
        assert_dropping_ends(player, process_id);
    });
}

// 5. Through the game loop with clocks, against our own `uci ab`: Engine A plays its move, the
//    program that does not answer loses by `Timeout` when its clock has run out, the game is
//    saved, and both processes have ended after the players are dropped.
#[test]
fn a_program_that_does_not_answer_loses_on_time_against_engine_a() {
    uci_binary();
    within_the_timeout(|| {
        let mut white = engine_a_player("ab");
        let mut black = stand_in_player("stubborn", "no-move");
        let white_process = running_process_of(&white);
        let black_process = running_process_of(&black);

        let time_control = TimeControl::new(
            SideTime::new(FAR, Duration::ZERO),
            SideTime::new(ms(400), Duration::ZERO),
            Duration::ZERO,
        );
        let mut store = MemoryStore::default();
        let record = play_game(
            &mut white,
            &mut black,
            &from_start(),
            Some(time_control),
            &mut store,
        )
        .unwrap_or_else(|error| panic!("the game must be played, but: {error}"));

        assert_eq!(record.white(), "ab");
        assert_eq!(record.black(), "stubborn");
        assert_eq!(record.result(), GameResult::WhiteWins);
        assert_eq!(record.reason(), Reason::Timeout);
        assert_eq!(record.moves().len(), 1, "Engine A's one move");
        let first = record.moves()[0].mv();
        assert!(
            legal_moves(&mut position(START_FEN))
                .as_slice()
                .contains(&first),
            "{first} is not a legal first move"
        );
        assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");
        assert_eq!(store.saved[0].reason(), Reason::Timeout);

        assert_dropping_ends(black, black_process);
        assert_dropping_ends(white, white_process);
    });
}

// ---------- a program that dies in a game ----------

// 6. A program whose process ends when it gets `go`: no move, without a clock and so without a
//    time to wait for. The player is gone after that, dropping it returns soon, and its process
//    has ended.
#[test]
fn a_program_that_dies_while_thinking_is_no_move() {
    within_the_timeout(|| {
        let mut player = stand_in_player("fragile", "dies-thinking");
        let process_id = running_process_of(&player);
        assert_eq!(player.new_game(), Ok(()));

        assert_eq!(ask_for_the_first_move(&mut player, None), None);

        assert_gone(&mut player);
        assert_dropping_ends(player, process_id);
    });
}

// 7. Through the game loop against our own `uci ab`, without clocks: the program that dies while
//    it thinks loses by `NoMove` and the game is saved. A second game with the same players is
//    not played: the error is `NotReady` with the dead program's name, and nothing more is saved.
#[test]
fn a_program_that_dies_loses_by_no_move_and_gives_no_second_game() {
    uci_binary();
    within_the_timeout(|| {
        let mut white = stand_in_player("fragile", "dies-thinking");
        let mut black = engine_a_player("ab");
        let white_process = running_process_of(&white);
        let black_process = running_process_of(&black);
        let mut store = MemoryStore::default();

        let first = play_game(&mut white, &mut black, &from_start(), None, &mut store)
            .unwrap_or_else(|error| panic!("the first game must be played, but: {error}"));
        assert_eq!(first.white(), "fragile");
        assert_eq!(first.black(), "ab");
        assert_eq!(first.result(), GameResult::BlackWins);
        assert_eq!(first.reason(), Reason::NoMove);
        assert!(first.moves().is_empty());
        assert_eq!(store.saved.len(), 1, "the game must be saved exactly once");

        match play_game(&mut white, &mut black, &from_start(), None, &mut store) {
            Err(GameError::NotReady { player, problem }) => {
                assert_eq!(player, "fragile");
                assert!(!problem.is_empty(), "the error must say what went wrong");
            }
            Err(other) => panic!("fragile is not ready, but the error is: {other}"),
            Ok(record) => panic!(
                "fragile is not ready, but a game was played: {:?} by {:?}",
                record.result(),
                record.reason()
            ),
        }
        assert_eq!(store.saved.len(), 1, "the second game must not be saved");

        assert_dropping_ends(white, white_process);
        assert_dropping_ends(black, black_process);
    });
}
