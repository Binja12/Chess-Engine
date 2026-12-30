//! # The arena program plays a match (arena, Jira B10: the command)
//!
//! **What is tested.** The program itself: `arena [--config FILE] MATCH_TYPE ENGINE_A ENGINE_B`.
//! - a match that is played: exit code 0, the match, its number of games and its totals on
//!   stdout, and the match with its games in `games.db` inside the `storage` folder; the printed
//!   totals are those of the saved games;
//! - the config is `arena.toml` in the current folder, or the file after `--config`;
//! - a wrong command line: exit code 2 and the usage on stderr;
//! - an unknown engine or match type, a config that is missing or wrong: exit code 1, a message
//!   on stderr that names it, and no database;
//! - an engine that does not start: exit code 1 and an error on stderr;
//! - openings from the book: a new seed is saved when the config has none, a fixed one gives the
//!   same openings every time; a match from the start position needs no book and has no seed.
//!
//! **The runs.** Every test has its own folder with its own config, and starts the program in it.
//! The engines are our own `uci` binary with the random engine, which the first test that needs it
//! builds, as in `uci_player_process_tests`. The programs are given a proxy that does not exist, so
//! that nothing can be downloaded. A program that runs longer than `TIMEOUT` is ended and fails
//! its test.
//!
//! Run only these tests with `cargo test -p arena --test arena_program_tests`.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use arena::openings::{Opening, OpeningReader, draw};
use arena::pgn::PgnReader;
use arena::sqlite_store::SqliteStore;
use arena::store::{GameRecord, GameResult, MatchId, MatchInfo, Store};

/// How long one run of the program may take before its test fails.
const TIMEOUT: Duration = Duration::from_secs(60);

/// A small opening book: six games of two moves each.
const BOOK: &str = "\
1. e4 e5 *

1. d4 d5 *

1. c4 c5 *

1. Nf3 Nf6 *

1. b3 b6 *

1. g3 g6 *
";

/// The match types of the tests' config.
const MATCH_TYPES: &str = "
[match_types.single]
games = 1
openings = \"start\"
time_seconds = 60
depth = 1

[match_types.pair]
games = 2
openings = \"start\"
time_seconds = 60
depth = 1

[match_types.many]
games = 6
openings = \"start\"
time_seconds = 60
depth = 1

[match_types.fresh]
games = 4
openings = \"book\"
time_seconds = 60
depth = 1

[match_types.fixed]
games = 4
openings = \"book\"
time_seconds = 60
depth = 1
seed = 7
";

// ---------- the uci binary ----------

/// The `uci` binary of this workspace, built once per test run. It is taken from the nearest
/// folder above the running test program that has it.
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
            .unwrap_or_else(|| panic!("no {file_name} above {}", test_program.display()))
    })
}

// ---------- the folder of a test ----------

/// What one run of the program gave.
struct Run {
    /// The exit code, or `None` when the program was ended from outside.
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Run {
    /// Checks that the exit code is `code`.
    fn assert_code(&self, code: i32) {
        assert_eq!(
            self.code,
            Some(code),
            "stdout:\n{}\nstderr:\n{}",
            self.stdout,
            self.stderr
        );
    }

    /// Checks that a line of stdout has `text` in it.
    fn assert_prints(&self, text: &str) {
        assert!(
            self.stdout.lines().any(|line| line.contains(text)),
            "stdout must have a line with `{text}`:\n{}",
            self.stdout
        );
    }

    /// Checks that the program failed with exit code 1 and that stderr names `name`.
    fn assert_fails_naming(&self, name: &str) {
        self.assert_code(1);
        assert!(
            self.stderr.contains(name),
            "stderr must name `{name}`:\n{}",
            self.stderr
        );
    }
}

/// A folder of one test, in which the program is started. It is removed when the test ends.
struct TestFolder {
    path: PathBuf,
}

impl TestFolder {
    /// An empty folder for the test called `test`.
    fn empty(test: &str) -> TestFolder {
        let path =
            std::env::temp_dir().join(format!("arena_program_tests_{}_{test}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the test folder must be created");
        TestFolder { path }
    }

    /// A folder with the tests' config as `arena.toml`, and no opening book.
    fn new(test: &str) -> TestFolder {
        let folder = TestFolder::empty(test);
        folder.write("arena.toml", &config());
        folder
    }

    /// Writes the file called `name`.
    fn write(&self, name: &str, text: &str) {
        fs::write(self.path.join(name), text).expect("the test's file must be written");
    }

    /// Runs the arena in this folder with `args` until it ends.
    fn run(&self, args: &[&str]) -> Run {
        // files and not pipes: the program can never wait for somebody to read them
        let (out, err) = (self.path.join("stdout.txt"), self.path.join("stderr.txt"));
        let file = |path: &Path| File::create(path).expect("the output file must be created");
        let nowhere = "http://127.0.0.1:9";
        let mut program = Command::new(env!("CARGO_BIN_EXE_arena"))
            .args(args)
            .current_dir(&self.path)
            .env("https_proxy", nowhere)
            .env("http_proxy", nowhere)
            .stdin(Stdio::null())
            .stdout(file(&out))
            .stderr(file(&err))
            .spawn()
            .expect("the arena must start");
        let deadline = Instant::now() + TIMEOUT;
        let status = loop {
            if let Some(status) = program.try_wait().expect("the arena can be looked at") {
                break status;
            }
            if Instant::now() > deadline {
                let _ = program.kill();
                let _ = program.wait();
                panic!("the arena did not end within {TIMEOUT:?}");
            }
            thread::sleep(Duration::from_millis(5));
        };
        let text = |path: &Path| {
            let bytes = fs::read(path).expect("the output must be readable");
            String::from_utf8_lossy(&bytes).into_owned()
        };
        Run {
            code: status.code(),
            stdout: text(&out),
            stderr: text(&err),
        }
    }

    /// The path of the database.
    fn db(&self) -> PathBuf {
        self.path.join("results").join("games.db")
    }

    /// The saved match with this number, and its games.
    fn saved_match(&self, number: i64) -> (MatchInfo, Vec<GameRecord>) {
        // opening would make a new database, so look first
        assert!(self.db().is_file(), "the database must be there");
        let store = SqliteStore::open(&self.db()).expect("the database must open");
        let id = MatchId::new(number);
        let info = store.match_info(id).expect("the match must be saved");
        let games = store.match_games(id).expect("the games must be readable");
        (info, games)
    }

    /// Checks that no database was made.
    fn assert_no_database(&self) {
        assert!(!self.db().exists(), "there must be no database");
    }
}

impl Drop for TestFolder {
    /// Removes the folder and everything in it.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// The text of the tests' config: `random` and `other` are our random engine, `ghost` is a
/// program that does not exist. One game is played at a time.
fn config() -> String {
    let uci = uci_binary().display();
    format!(
        "[arena]\n\
         parallel_games = 1\n\
         storage = \"results\"\n\
         rating = \"elo\"\n\
         [openings]\n\
         file = \"book.pgn\"\n\
         [engines.random]\n\
         program = '{uci}'\n\
         args = [\"random\"]\n\
         [engines.other]\n\
         program = '{uci}'\n\
         args = [\"random\"]\n\
         [engines.ghost]\n\
         program = \"no/such/program\"\n\
         {MATCH_TYPES}"
    )
}

/// The openings of the small book.
fn book() -> Vec<Opening> {
    PgnReader::new()
        .read(BOOK)
        .expect("the small book must be readable")
}

/// The totals line for `games`, counted here by the names and results: wins, draws and losses of
/// `engine_a`, or of White when both engines are the same.
fn totals_line(info: &MatchInfo, games: &[GameRecord]) -> String {
    let (mut wins, mut draws, mut losses) = (0, 0, 0);
    for game in games {
        let a_is_white = game.white() == info.engine_a();
        match game.result() {
            GameResult::Draw => draws += 1,
            GameResult::WhiteWins if a_is_white => wins += 1,
            GameResult::BlackWins if !a_is_white => wins += 1,
            _ => losses += 1,
        }
    }
    let score = f64::from(wins) + f64::from(draws) / 2.0;
    format!("wins {wins}, draws {draws}, losses {losses}, score {score}")
}

/// The openings of `games`, in order.
fn openings_of(games: &[GameRecord]) -> Vec<Opening> {
    games.iter().map(|game| game.opening().clone()).collect()
}

// ---------- a match that is played ----------

// 1. An engine plays itself: exit code 0, the match, its games and its totals are printed, and
//    all of it is in the database.
#[test]
fn a_match_is_played_printed_and_saved() {
    let folder = TestFolder::new("played");
    let run = folder.run(&["pair", "random", "random"]);
    run.assert_code(0);
    let (info, games) = folder.saved_match(1);
    assert_eq!(info, MatchInfo::new("pair", "random", "random", 2, None));
    assert_eq!(games.len(), 2);
    run.assert_prints("match 1: random vs random");
    run.assert_prints("games: 2 of 2");
    run.assert_prints(&totals_line(&info, &games));
}

// 2. Two different engines: engine A is White first, then the colors are swapped, and the
//    printed totals are engine A's. The games have the time of the match type.
#[test]
fn the_printed_totals_are_those_of_the_saved_games() {
    let folder = TestFolder::new("totals");
    let run = folder.run(&["many", "other", "random"]);
    run.assert_code(0);
    let (info, games) = folder.saved_match(1);
    assert_eq!(info, MatchInfo::new("many", "other", "random", 6, None));
    let whites: Vec<&str> = games.iter().map(GameRecord::white).collect();
    assert_eq!(whites, ["other", "random"].repeat(3));
    for game in &games {
        let clocks = game.time_control().expect("the games have clocks");
        assert_eq!(clocks.white().time(), Duration::from_secs(60));
        assert_eq!(clocks.black().time(), Duration::from_secs(60));
    }
    run.assert_prints("match 1: other vs random");
    run.assert_prints("games: 6 of 6");
    run.assert_prints(&totals_line(&info, &games));
}

// 3. A second match goes into the same database under the next number.
#[test]
fn a_second_match_gets_the_next_number() {
    let folder = TestFolder::new("second");
    folder.run(&["single", "random", "other"]).assert_code(0);
    let run = folder.run(&["single", "other", "random"]);
    run.assert_code(0);
    run.assert_prints("match 2: other vs random");
    run.assert_prints("games: 1 of 1");
    assert_eq!(folder.saved_match(1).1.len(), 1);
    assert_eq!(folder.saved_match(2).1.len(), 1);
}

// 4. `--config` names another file. Paths in it are read from the folder the arena is started
//    in, not from the file's folder.
#[test]
fn the_config_can_be_named() {
    let folder = TestFolder::empty("named_config");
    fs::create_dir(folder.path.join("settings")).expect("the folder must be created");
    folder.write("settings/mine.toml", &config());
    let run = folder.run(&[
        "--config",
        "settings/mine.toml",
        "single",
        "random",
        "random",
    ]);
    run.assert_code(0);
    assert_eq!(folder.saved_match(1).1.len(), 1);
}

// 5. A match from the start position needs no opening book: the missing file is not asked for.
#[test]
fn a_match_from_the_start_position_needs_no_book() {
    let folder = TestFolder::new("no_book");
    folder.run(&["pair", "random", "other"]).assert_code(0);
    let (info, games) = folder.saved_match(1);
    assert_eq!(info.seed(), None);
    assert!(games.iter().all(|game| game.opening().moves().is_empty()));
    assert!(!folder.path.join("book.pgn").exists());
}

// ---------- openings from the book ----------

// 6. A book match without a seed in the config saves the seed it took: drawing with it again
//    gives the openings that were played. Another run takes another seed.
#[test]
fn a_book_match_without_a_seed_saves_a_new_one() {
    let folder = TestFolder::new("new_seed");
    folder.write("book.pgn", BOOK);
    let mut seeds = Vec::new();
    for number in [1, 2] {
        folder.run(&["fresh", "random", "other"]).assert_code(0);
        let (info, games) = folder.saved_match(number);
        let seed = info.seed().expect("the match must have a seed");
        let drawn = draw(&book(), 2, seed).expect("the book has two openings");
        let expected = [&drawn[0], &drawn[0], &drawn[1], &drawn[1]].map(Opening::clone);
        assert!(openings_of(&games) == expected, "the openings of the seed");
        seeds.push(seed);
    }
    assert_ne!(seeds[0], seeds[1]);
}

// 7. A book match with a fixed seed saves that seed, and a second run plays the same openings as
//    match 2.
#[test]
fn a_fixed_seed_plays_the_same_openings_every_time() {
    let folder = TestFolder::new("fixed_seed");
    folder.write("book.pgn", BOOK);
    for number in [1, 2] {
        let run = folder.run(&["fixed", "random", "other"]);
        run.assert_code(0);
        run.assert_prints(&format!("match {number}: random vs other"));
    }
    let (first, first_games) = folder.saved_match(1);
    let (second, second_games) = folder.saved_match(2);
    assert_eq!(first.seed(), Some(7));
    assert_eq!(second.seed(), Some(7));
    let openings = openings_of(&first_games);
    assert_eq!(openings.len(), 4);
    assert!(openings == openings_of(&second_games));
    // each opening is played with both colors
    assert!(openings[0] == openings[1] && openings[2] == openings[3]);
    assert!(openings[0] != openings[2]);
}

// ---------- a wrong command line ----------

// 8. Too few or too many arguments: exit code 2, the usage on stderr, and nothing is played.
#[test]
fn a_wrong_number_of_arguments_shows_the_usage() {
    let folder = TestFolder::new("usage");
    let wrong: [&[&str]; 7] = [
        &[],
        &["pair"],
        &["pair", "random"],
        &["pair", "random", "random", "random"],
        &["--config"],
        &["--config", "arena.toml"],
        &["--config", "arena.toml", "pair", "random"],
    ];
    for args in wrong {
        let run = folder.run(args);
        run.assert_code(2);
        assert!(
            run.stderr.to_lowercase().contains("usage"),
            "{args:?} must show the usage:\n{}",
            run.stderr
        );
    }
    folder.assert_no_database();
}

// ---------- names and files that do not exist ----------

// 9. An engine that is not in the config, as the first or the second one, is named on stderr.
#[test]
fn an_unknown_engine_is_an_error() {
    let folder = TestFolder::new("unknown_engine");
    for args in [["pair", "nobody", "random"], ["pair", "random", "nobody"]] {
        folder.run(&args).assert_fails_naming("nobody");
        folder.assert_no_database();
    }
}

// 10. A match type that is not in the config is named on stderr.
#[test]
fn an_unknown_match_type_is_an_error() {
    let folder = TestFolder::new("unknown_type");
    folder
        .run(&["blitz", "random", "random"])
        .assert_fails_naming("blitz");
    folder.assert_no_database();
}

// 11. A config that is missing is named on stderr: the default one and one that was asked for.
#[test]
fn a_missing_config_is_an_error() {
    let folder = TestFolder::empty("missing_config");
    folder
        .run(&["pair", "random", "random"])
        .assert_fails_naming("arena.toml");
    folder
        .run(&["--config", "mine.toml", "pair", "random", "random"])
        .assert_fails_naming("mine.toml");
    folder.assert_no_database();
}

// 12. A config with a wrong setting is an error that names the setting.
#[test]
fn a_wrong_config_is_an_error() {
    let folder = TestFolder::empty("wrong_config");
    let text = config().replace("games = 2\n", "games = 0\n");
    folder.write("arena.toml", &text);
    folder
        .run(&["single", "random", "random"])
        .assert_fails_naming("match_types.pair.games");
    folder.assert_no_database();
}

// 13. An engine whose program does not exist: the match is stopped, exit code 1, and stderr
//     names the engine.
#[test]
fn an_engine_that_does_not_start_is_an_error() {
    let folder = TestFolder::new("ghost");
    folder
        .run(&["many", "random", "ghost"])
        .assert_fails_naming("ghost");
    let (info, games) = folder.saved_match(1);
    assert_eq!(info.engine_b(), "ghost");
    assert!(games.is_empty());
}
