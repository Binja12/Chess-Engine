//! # Games kept in a SQLite database (arena, Jira B2: the SQLite store)
//!
//! **What is tested.** `SqliteStore::open(path)` and its `Store` contract for games:
//! `save_game(match_id, game)` adds a game of a match to the database file, `games()` gives all
//! kept games in the order they were saved. The games of a file here are all of match 1.
//! - a new database: the file and its `games` table are made, there are no games, and the format
//!   number (`PRAGMA user_version`) is 2;
//! - a game reads back equal to what was saved: the names, the opening (start position and
//!   moves), the time control, every played move with its `used` and `left`, the result and the
//!   reason; with clocks and without, with played moves and without;
//! - several games come back in the order of saving, with the ids 1, 2, 3 ...; they are still
//!   there after the file is opened again, and a later game comes after them; the same game saved
//!   twice is kept twice; saving a game changes nothing of the games before it;
//! - openings from other positions, without moves, and long ones; every result with every reason;
//!   promotions, castling and en passant, in the opening and in the played moves;
//! - names with quotes, commas, spaces, other alphabets, and empty names;
//! - times: different clocks for the two sides, a margin, fractions down to one nanosecond, zero,
//!   and very long times, all read back exactly;
//! - the saved row has exactly the written-down text, column by column;
//! - folders of the path that are missing are made; a file that is not a database, a path that is
//!   a folder and a database with another format number are errors of `open`;
//! - a row that was changed by hand into something that cannot be a game is an error of
//!   `games()` that names the row as `game <id>`, never a panic;
//! - every error text starts with `storage: `.
//!
//! **The files.** Every test has its own folder under the system's temporary folder and removes
//! it at the end. The tests look into the database file, and change it by hand, with `rusqlite`
//! directly, always while no store has the file open.
//!
//! Run only these tests with `cargo test -p arena --test sqlite_store_tests`.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use arena::game::{Clock, Player, SideTime, TimeControl, play_game};
use arena::openings::Opening;
use arena::sqlite_store::SqliteStore;
use arena::store::{
    GameRecord, GameResult, MatchId, MatchInfo, PlayedMove, Reason, Store, StoreError,
};
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use rusqlite::Connection;

/// The name of the engine that usually plays White.
const IVORY: &str = "Ivory";

/// The name of the engine that usually plays Black.
const EBONY: &str = "Ebony";

/// The name of the database file in most tests.
const DB_NAME: &str = "games.db";

/// Fool's mate, `1. f3 e5 2. g4 Qh4#`: the shortest game, Black wins.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// The first 16 half-moves of a Ruy Lopez: both sides castle on the king's side on the way.
const RUY_LOPEZ: [&str; 16] = [
    "e2e4", "e7e5", "g1f3", "b8c6", "f1b5", "a7a6", "b5a4", "g8f6", "e1g1", "f8e7", "f1e1", "b7b5",
    "a4b3", "d7d6", "c2c3", "e8g8",
];

/// Six more moves of the same Ruy Lopez, played after the 16 of `RUY_LOPEZ`.
const AFTER_THE_RUY_LOPEZ: [&str; 6] = ["h2h3", "c6a5", "b3c2", "c7c5", "d2d4", "d8c7"];

/// Kings and rooks on their home squares with nothing between them: both sides can castle to
/// both sides.
const BOTH_CAN_CASTLE: &str = "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R w KQkq - 0 1";

/// Four pawns of each side one step before promotion, each with an empty square ahead or a
/// knight to take.
const PAWNS_BEFORE_PROMOTION: &str = "1n4n1/P1P2P1P/8/k7/7K/8/p1p2p1p/1N4N1 w - - 0 1";

/// Black to move can push `d7d5` next to the white pawn on e5, and White can later push `c2c4`
/// next to the black pawn on d4: an en passant capture for each side.
const PAWNS_BEFORE_EN_PASSANT: &str = "4k3/3p4/8/4P3/3p4/8/2P5/4K3 b - - 0 1";

/// A position that has an en passant square: White can take `e5d6` at once.
const EN_PASSANT_AT_ONCE: &str = "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2";

/// A position from the middle of a game: Black to move, only some castling rights left, and
/// both move counters far from their start.
const MIDDLE_OF_A_GAME: &str = "r3k2r/8/8/8/8/8/8/R3K2R b Kq - 37 59";

/// Only the two kings.
const ONLY_KINGS: &str = "4k3/8/8/8/8/8/8/4K3 w - - 0 1";

/// The text of every result in the `result` column.
const RESULT_TEXTS: [(GameResult, &str); 3] = [
    (GameResult::WhiteWins, "1-0"),
    (GameResult::BlackWins, "0-1"),
    (GameResult::Draw, "1/2-1/2"),
];

/// The text of every reason in the `reason` column.
const REASON_TEXTS: [(Reason, &str); 8] = [
    (Reason::Checkmate, "checkmate"),
    (Reason::Stalemate, "stalemate"),
    (Reason::FiftyMoves, "fifty moves"),
    (Reason::Repetition, "repetition"),
    (Reason::InsufficientMaterial, "insufficient material"),
    (Reason::IllegalMove, "illegal move"),
    (Reason::NoMove, "no move"),
    (Reason::Timeout, "timeout"),
];

/// The names of the columns of the `games` table, sorted by name.
const COLUMNS_SORTED: [&str; 10] = [
    "black",
    "id",
    "match_id",
    "moves",
    "opening",
    "reason",
    "result",
    "start",
    "time_control",
    "white",
];

// ---------- the test folder ----------

/// A folder of one test under the system's temporary folder. It is removed, with everything in
/// it, when the test ends, also when the test fails.
struct TestFolder {
    path: PathBuf,
}

impl TestFolder {
    /// A new empty folder for the test called `test`.
    fn new(test: &str) -> TestFolder {
        let path = std::env::temp_dir().join(format!(
            "arena_sqlite_store_tests_{}_{test}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the test folder must be created");
        TestFolder { path }
    }

    /// The path of the folder itself.
    fn path(&self) -> &Path {
        &self.path
    }

    /// The path of `name` inside the folder.
    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// The path of the database file most tests use.
    fn db(&self) -> PathBuf {
        self.join(DB_NAME)
    }
}

impl Drop for TestFolder {
    /// Removes the folder and everything in it.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

// ---------- times ----------

/// `n` whole seconds.
fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// `n` milliseconds.
fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// `seconds` whole seconds and `nanos` nanoseconds.
fn precise(seconds: u64, nanos: u32) -> Duration {
    Duration::new(seconds, nanos)
}

/// A side's clock with `time` and `increment`.
fn side(time: Duration, increment: Duration) -> SideTime {
    SideTime::new(time, increment)
}

/// The time control where both sides have `time` and `increment`, with no margin.
fn both_sides(time: Duration, increment: Duration) -> TimeControl {
    TimeControl::new(side(time, increment), side(time, increment), Duration::ZERO)
}

// ---------- positions, moves, openings and games ----------

/// One played move as a test writes it: the move in UCI form, the time it took, and what was
/// left on its player's clock.
type Timed = (&'static str, Duration, Option<Duration>);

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

/// The moves as UCI text (e.g. `e2e4`), to compare and for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// The moves of `record` without their times, in the order they were played.
fn played(record: &GameRecord) -> Vec<Move> {
    record.moves().iter().map(|played| played.mv()).collect()
}

/// The record of a game between `white` and `black` from `opening`, in which `moves` were played
/// after the opening. Every move must be legal where it is played.
fn record(
    white: &str,
    black: &str,
    opening: Opening,
    time_control: Option<TimeControl>,
    moves: &[Timed],
    result: GameResult,
    reason: Reason,
) -> GameRecord {
    let mut pos = opening.start().clone();
    for &mv in opening.moves() {
        pos.make_move(mv);
    }
    let mut played = Vec::new();
    for &(text, used, left) in moves {
        let mv = legal(&pos, text);
        pos.make_move(mv);
        played.push(PlayedMove::new(mv, used, left));
    }
    GameRecord::new(white, black, opening, time_control, played, result, reason)
}

/// The moves `moves` as the played moves of a timed game: move number `n` (from 0) took `n + 1`
/// tenths of a second and left `100 - n` seconds.
fn with_clocks(moves: &[&'static str]) -> Vec<Timed> {
    let mut timed = Vec::new();
    for (n, &text) in (0u64..).zip(moves) {
        timed.push((text, ms(100 * (n + 1)), Some(secs(100 - n))));
    }
    timed
}

/// The moves `moves` as the played moves of a game without clocks: move number `n` (from 0) took
/// `n + 1` tenths of a second, and nothing is left on a clock.
fn without_clocks(moves: &[&'static str]) -> Vec<Timed> {
    let mut timed = Vec::new();
    for (n, &text) in (0u64..).zip(moves) {
        timed.push((text, ms(100 * (n + 1)), None));
    }
    timed
}

/// A small timed game after an opening of two moves. White has 120 s + 1 s, Black 60 s + 0.5 s,
/// the margin is 0.05 s, and three moves were played before Black lost on time.
fn small_timed_game() -> GameRecord {
    record(
        IVORY,
        EBONY,
        opening(START_FEN, &["e2e4", "e7e5"]),
        Some(TimeControl::new(
            side(secs(120), secs(1)),
            side(secs(60), ms(500)),
            ms(50),
        )),
        &[
            ("g1f3", ms(3_120), Some(ms(117_880))),
            ("b8c6", ms(500), Some(secs(60))),
            ("f1c4", Duration::ZERO, Some(ms(118_880))),
        ],
        GameResult::WhiteWins,
        Reason::Timeout,
    )
}

/// A small game without clocks and without opening moves: Fool's mate.
fn small_game_without_clocks() -> GameRecord {
    record(
        "Random",
        "Engine A",
        from_start(),
        None,
        &[
            ("f2f3", precise(0, 1), None),
            ("e7e5", secs(2), None),
            ("g2g4", ms(250), None),
            ("d8h4", ms(1_500), None),
        ],
        GameResult::BlackWins,
        Reason::Checkmate,
    )
}

/// A timed game that differs from every other `numbered` game: `n` is in its names, in its
/// clocks and in the times of its two moves.
fn numbered(n: u64) -> GameRecord {
    record(
        &format!("white {n}"),
        &format!("black {n}"),
        opening(START_FEN, &["d2d4", "d7d5"]),
        Some(both_sides(secs(60 + n), ms(n))),
        &[
            ("c2c4", secs(n), Some(secs(60))),
            ("e7e6", ms(n), Some(secs(60 + n))),
        ],
        GameResult::Draw,
        Reason::Repetition,
    )
}

/// A game of no moves between `white` and `black` from the start position, without clocks.
fn game_of(white: &str, black: &str) -> GameRecord {
    record(
        white,
        black,
        from_start(),
        None,
        &[],
        GameResult::WhiteWins,
        Reason::NoMove,
    )
}

/// A timed game of one move, `e2e4`, with the given clocks, time used and time left.
fn game_with_times(time_control: TimeControl, used: Duration, left: Duration) -> GameRecord {
    record(
        IVORY,
        EBONY,
        from_start(),
        Some(time_control),
        &[("e2e4", used, Some(left))],
        GameResult::BlackWins,
        Reason::NoMove,
    )
}

/// Checks that the game `kept` is equal to the game `saved`: the names, the opening's start
/// position and moves, the time control, every played move with its times, the result and the
/// reason. `what` says which game it is, for the failure message.
fn assert_same_game(kept: &GameRecord, saved: &GameRecord, what: &str) {
    assert_eq!(kept.white(), saved.white(), "{what}: White's name");
    assert_eq!(kept.black(), saved.black(), "{what}: Black's name");
    assert_eq!(
        kept.opening().start().to_fen(),
        saved.opening().start().to_fen(),
        "{what}: the opening's start position"
    );
    assert_eq!(
        texts(kept.opening().moves()),
        texts(saved.opening().moves()),
        "{what}: the opening's moves"
    );
    assert!(
        kept.opening() == saved.opening(),
        "{what}: the opening must be equal: {:?} and {:?}",
        kept.opening(),
        saved.opening()
    );
    assert_eq!(
        kept.time_control(),
        saved.time_control(),
        "{what}: the time control"
    );
    assert_eq!(
        texts(&played(kept)),
        texts(&played(saved)),
        "{what}: the played moves"
    );
    for (place, (kept, saved)) in kept.moves().iter().zip(saved.moves()).enumerate() {
        assert_eq!(kept.mv(), saved.mv(), "{what}: played move {place}");
        assert_eq!(
            kept.used(),
            saved.used(),
            "{what}: the time used for played move {place}"
        );
        assert_eq!(
            kept.left(),
            saved.left(),
            "{what}: the time left after played move {place}"
        );
    }
    assert_eq!(kept.moves(), saved.moves(), "{what}: the played moves");
    assert_eq!(kept.result(), saved.result(), "{what}: the result");
    assert_eq!(kept.reason(), saved.reason(), "{what}: the reason");
}

/// Checks that `kept` has the same games as `saved`, in the same order.
fn assert_same_games(kept: &[GameRecord], saved: &[GameRecord]) {
    assert_eq!(kept.len(), saved.len(), "the number of kept games");
    for (place, (kept, saved)) in kept.iter().zip(saved).enumerate() {
        assert_same_game(kept, saved, &format!("game {}", place + 1));
    }
}

// ---------- the store ----------

/// The store of the database file at `file`. Panics when it cannot be opened.
fn open(file: &Path) -> SqliteStore {
    SqliteStore::open(file).unwrap_or_else(|error| panic!("{} must open: {error}", file.display()))
}

/// The error of opening the store at `file`. Panics when it opens.
fn open_error(file: &Path) -> StoreError {
    match SqliteStore::open(file) {
        Ok(_) => panic!("{} must not open", file.display()),
        Err(error) => error,
    }
}

/// The one match of the file, match 1, that all games of these tests belong to. It is made when
/// the file does not have it yet.
fn the_match(store: &mut SqliteStore) -> MatchId {
    let first = MatchId::new(1);
    if store.match_info(first).is_err() {
        let made = store
            .new_match(&MatchInfo::new("test", IVORY, EBONY, 10, None))
            .unwrap_or_else(|error| panic!("the match must be made: {error}"));
        assert_eq!(made, first, "the first match of a file is match 1");
    }
    first
}

/// Saves `games` in `store`, in order, as games of `the_match`. Panics when one cannot be saved.
fn save_all(store: &mut SqliteStore, games: &[GameRecord]) {
    let match_id = the_match(store);
    for (place, game) in games.iter().enumerate() {
        store
            .save_game(match_id, game)
            .unwrap_or_else(|error| panic!("game {} must be saved: {error}", place + 1));
    }
}

/// The games `store` keeps. Panics when they cannot be read.
fn kept_in(store: &SqliteStore) -> Vec<GameRecord> {
    store
        .games()
        .unwrap_or_else(|error| panic!("the games must be read: {error}"))
}

/// Opens the database at `file`, saves `games` in it and closes it again.
fn save_into(file: &Path, games: &[GameRecord]) {
    let mut store = open(file);
    save_all(&mut store, games);
}

/// The games of the database at `file`, read by a store that is opened for it and closed again.
fn read_from(file: &Path) -> Vec<GameRecord> {
    kept_in(&open(file))
}

/// Saves `game` alone in a new database in a new folder of the test called `test`, closes the
/// database, opens it again and checks that the one game it gives is equal to `game`.
fn assert_reads_back(test: &str, game: &GameRecord) {
    let folder = TestFolder::new(test);
    let file = folder.db();
    save_into(&file, std::slice::from_ref(game));
    assert_same_games(&read_from(&file), std::slice::from_ref(game));
}

/// Checks that an error text starts with `storage: `.
fn assert_storage_error_text(error: &StoreError) {
    let text = error.to_string();
    assert!(
        text.starts_with("storage: "),
        "the error must start with `storage: `: {text}"
    );
}

// ---------- looking into the file, and changing it by hand ----------

/// One row of the `games` table, as it is written in the file.
#[derive(Clone, Debug, PartialEq)]
struct SavedRow {
    id: i64,
    match_id: i64,
    white: String,
    black: String,
    time_control: Option<String>,
    start: String,
    opening: String,
    moves: String,
    result: String,
    reason: String,
}

/// A connection to the database file at `file`, to look into it and to change it by hand.
fn connect(file: &Path) -> Connection {
    Connection::open(file)
        .unwrap_or_else(|error| panic!("{} must open with rusqlite: {error}", file.display()))
}

/// Every row of the `games` table of the database at `file`, in the order of the ids.
fn saved_rows(file: &Path) -> Vec<SavedRow> {
    let db = connect(file);
    let mut statement = db
        .prepare(
            "SELECT id, match_id, white, black, time_control, start, opening, moves, result, \
             reason FROM games ORDER BY id",
        )
        .expect("the games table must have the written-down columns");
    let rows = statement
        .query_map([], |row| {
            Ok(SavedRow {
                id: row.get(0)?,
                match_id: row.get(1)?,
                white: row.get(2)?,
                black: row.get(3)?,
                time_control: row.get(4)?,
                start: row.get(5)?,
                opening: row.get(6)?,
                moves: row.get(7)?,
                result: row.get(8)?,
                reason: row.get(9)?,
            })
        })
        .expect("the rows must be readable");
    let rows: Vec<SavedRow> = rows
        .map(|row| row.expect("every column must have its written-down type"))
        .collect();
    rows
}

/// The one row of a database at `file` that holds exactly one game.
fn only_row(file: &Path) -> SavedRow {
    let mut rows = saved_rows(file);
    assert_eq!(rows.len(), 1, "the database must hold one game: {rows:?}");
    rows.remove(0)
}

/// Changes the text in `column` of the row `id` to `value`, in the database at `file`.
fn change_row(file: &Path, id: i64, column: &str, value: &str) {
    let db = connect(file);
    let changed = db
        .execute(
            &format!("UPDATE games SET {column} = ?1 WHERE id = ?2"),
            rusqlite::params![value, id],
        )
        .unwrap_or_else(|error| panic!("{column} of row {id} must be changed: {error}"));
    assert_eq!(changed, 1, "exactly row {id} must be changed");
}

/// The format number (`PRAGMA user_version`) of the database at `file`.
fn format_number(file: &Path) -> i64 {
    connect(file)
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("the format number must be readable")
}

/// Sets the format number (`PRAGMA user_version`) of the database at `file` to `number`.
fn set_format_number(file: &Path, number: i64) {
    connect(file)
        .execute_batch(&format!("PRAGMA user_version = {number}"))
        .expect("the format number must be set");
}

// ---------- rows changed by hand ----------

/// The three good games of a database before one of its rows is changed by hand. All three have
/// the opening `e2e4 e7e5`, the time control `120+1 120+1 0` and the played moves
/// `g1f3 1 120, b8c6 2 119`; only the names differ.
fn three_good_games() -> Vec<GameRecord> {
    let mut games = Vec::new();
    for n in 1..=3 {
        games.push(record(
            &format!("white {n}"),
            &format!("black {n}"),
            opening(START_FEN, &["e2e4", "e7e5"]),
            Some(both_sides(secs(120), secs(1))),
            &[
                ("g1f3", secs(1), Some(secs(120))),
                ("b8c6", secs(2), Some(secs(119))),
            ],
            GameResult::Draw,
            Reason::Repetition,
        ));
    }
    games
}

/// Makes a database of the three good games at `file`, changes `column` of its row `id` to
/// `value` by hand, and gives what `games()` of a store opened on it answers.
fn games_after_change(
    file: &Path,
    id: i64,
    column: &str,
    value: &str,
) -> Result<Vec<GameRecord>, StoreError> {
    save_into(file, &three_good_games());
    change_row(file, id, column, value);
    open(file).games()
}

/// Checks that `answer` is an error whose text starts with `storage: ` and names the row as
/// `game <id>`. `what` says what was changed, for the failure message.
fn assert_names_game(answer: Result<Vec<GameRecord>, StoreError>, id: i64, what: &str) {
    let error = match answer {
        Ok(games) => panic!("{what} in row {id} must be an error, but {games:?} was read"),
        Err(error) => error,
    };
    assert_storage_error_text(&error);
    let text = error.to_string();
    assert!(
        text.contains(&format!("game {id}")),
        "{what} in row {id}: the error must name `game {id}`: {text}"
    );
}

/// Checks every value of `values`: a database of three good games in which one row has the value
/// in `column` cannot be read, and the error names that row. The changed row is the first, the
/// second and the third in turn. `test` names the folder of the test.
fn assert_refused(test: &str, column: &str, values: &[&str]) {
    let folder = TestFolder::new(test);
    for (place, value) in (0i64..).zip(values) {
        let id = place % 3 + 1;
        let file = folder.join(&format!("changed_{place}.db"));
        let answer = games_after_change(&file, id, column, value);
        assert_names_game(answer, id, &format!("{column} = `{value}`"));
    }
}

// ---------- a scripted player ----------

/// A player that plays a fixed list of moves, one per ask. When the list has run out it gives no
/// move.
struct Scripted {
    name: String,
    /// The moves it still has to play (UCI text), the next one first.
    script: VecDeque<&'static str>,
}

impl Scripted {
    /// The player called `name` that plays `moves` in order.
    fn plays(name: &str, moves: &[&'static str]) -> Scripted {
        Scripted {
            name: name.to_string(),
            script: moves.iter().copied().collect(),
        }
    }
}

impl Player for Scripted {
    fn name(&self) -> &str {
        &self.name
    }

    /// Nothing to do: a script does not care which game it is in.
    fn new_game(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// The next move of the script, or no move when the script has run out.
    fn next_move(
        &mut self,
        pos: &Position,
        _start: &Position,
        _moves: &[Move],
        _clock: Option<Clock>,
    ) -> Option<Move> {
        let text = self.script.pop_front()?;
        Some(legal(pos, text))
    }
}

// ---------- a new database ----------

// 1. A new database has no games.
#[test]
fn a_new_database_has_no_games() {
    let folder = TestFolder::new("new_no_games");
    let store = open(&folder.db());
    assert!(kept_in(&store).is_empty());
}

// 2. Opening a path where no file is makes the file, before any game is saved.
#[test]
fn opening_a_missing_file_creates_it() {
    let folder = TestFolder::new("new_file");
    let file = folder.db();
    assert!(!file.exists());

    let store = open(&file);

    assert!(file.is_file(), "the database file must exist");
    drop(store);
    assert!(file.is_file(), "the database file must still exist");
}

// 3. A new database has the table `games` with the written-down columns, and `id` is its key.
#[test]
fn a_new_database_has_the_games_table_with_its_columns() {
    let folder = TestFolder::new("new_columns");
    let file = folder.db();
    drop(open(&file));

    let db = connect(&file);
    let mut statement = db
        .prepare("SELECT name, pk FROM pragma_table_info('games')")
        .expect("the columns must be readable");
    let columns = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .expect("the columns must be readable");
    let columns: Vec<(String, i64)> = columns
        .map(|column| column.expect("a column must be readable"))
        .collect();

    let mut names: Vec<&str> = columns.iter().map(|(name, _)| name.as_str()).collect();
    names.sort();
    assert_eq!(names, COLUMNS_SORTED);
    let keys: Vec<&str> = columns
        .iter()
        .filter(|(_, key)| *key != 0)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(keys, ["id"], "the key of the table is the id");
}

// 4. The format number of a new database is 2, and it stays 2 when games are saved and when the
//    file is opened again.
#[test]
fn the_format_number_of_a_database_is_2() {
    let folder = TestFolder::new("format_number");
    let file = folder.db();

    drop(open(&file));
    assert_eq!(format_number(&file), 2, "a new database");

    save_into(&file, &[small_timed_game()]);
    assert_eq!(format_number(&file), 2, "after a game was saved");

    drop(open(&file));
    assert_eq!(format_number(&file), 2, "after the file was opened again");
}

// ---------- one game reads back ----------

// 5. A timed game reads back equal to what was saved, from the store that saved it: the names,
//    the opening, the time control, every played move with its times, the result and the reason.
#[test]
fn a_timed_game_reads_back_as_it_was_saved() {
    let folder = TestFolder::new("timed_game");
    let game = small_timed_game();
    let mut store = open(&folder.db());
    let match_id = the_match(&mut store);
    store
        .save_game(match_id, &game)
        .expect("the game must be saved");

    let kept = kept_in(&store);

    assert_eq!(kept.len(), 1);
    assert_same_game(&kept[0], &game, "the timed game");
    // spelled out, so this test does not lean on the helper alone
    assert_eq!(kept[0].white(), IVORY);
    assert_eq!(kept[0].black(), EBONY);
    assert_eq!(kept[0].opening().start().to_fen(), START_FEN);
    assert_eq!(texts(kept[0].opening().moves()), ["e2e4", "e7e5"]);
    let control = kept[0]
        .time_control()
        .expect("a timed game has its time control");
    assert_eq!(control.white().time(), secs(120));
    assert_eq!(control.white().increment(), secs(1));
    assert_eq!(control.black().time(), secs(60));
    assert_eq!(control.black().increment(), ms(500));
    assert_eq!(control.margin(), ms(50));
    assert_eq!(texts(&played(&kept[0])), ["g1f3", "b8c6", "f1c4"]);
    assert_eq!(kept[0].moves()[0].used(), ms(3_120));
    assert_eq!(kept[0].moves()[0].left(), Some(ms(117_880)));
    assert_eq!(kept[0].moves()[1].used(), ms(500));
    assert_eq!(kept[0].moves()[1].left(), Some(secs(60)));
    assert_eq!(kept[0].moves()[2].used(), Duration::ZERO);
    assert_eq!(kept[0].moves()[2].left(), Some(ms(118_880)));
    assert_eq!(kept[0].result(), GameResult::WhiteWins);
    assert_eq!(kept[0].reason(), Reason::Timeout);
}

// 6. A game without clocks reads back equal: no time control, and nothing left on a clock after
//    any of its moves, which still have the time they took.
#[test]
fn a_game_without_clocks_reads_back_as_it_was_saved() {
    let folder = TestFolder::new("no_clocks");
    let file = folder.db();
    let game = small_game_without_clocks();
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_eq!(kept.len(), 1);
    assert_same_game(&kept[0], &game, "the game without clocks");
    assert_eq!(kept[0].time_control(), None);
    assert_eq!(texts(&played(&kept[0])), FOOLS_MATE);
    for (place, played) in kept[0].moves().iter().enumerate() {
        assert_eq!(played.left(), None, "move {place}");
    }
    assert_eq!(kept[0].moves()[0].used(), precise(0, 1));
    assert_eq!(kept[0].moves()[3].used(), ms(1_500));
}

// 7. A game in which no move was played reads back with no moves, with clocks and without, and
//    with opening moves and without.
#[test]
fn a_game_with_no_played_moves_reads_back_with_no_moves() {
    let folder = TestFolder::new("no_moves");
    let file = folder.db();
    let games = [
        record(
            IVORY,
            EBONY,
            from_start(),
            Some(both_sides(secs(120), secs(1))),
            &[],
            GameResult::BlackWins,
            Reason::Timeout,
        ),
        record(
            IVORY,
            EBONY,
            from_start(),
            None,
            &[],
            GameResult::BlackWins,
            Reason::NoMove,
        ),
        record(
            IVORY,
            EBONY,
            opening(START_FEN, &["e2e4", "e7e5", "g1f3"]),
            None,
            &[],
            GameResult::WhiteWins,
            Reason::IllegalMove,
        ),
    ];
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    for (place, game) in kept.iter().enumerate() {
        assert!(game.moves().is_empty(), "game {}", place + 1);
    }
    assert_eq!(kept[0].time_control(), Some(both_sides(secs(120), secs(1))));
    assert_eq!(
        texts(kept[2].opening().moves()),
        ["e2e4", "e7e5", "g1f3"],
        "the opening's moves are not played moves"
    );
}

// 8. What is left after a move is kept move by move: a game with a time control in which one
//    move has nothing left on a clock reads back with exactly that move so.
#[test]
fn a_move_with_nothing_left_among_moves_with_a_clock_reads_back_as_it_was_saved() {
    let game = record(
        IVORY,
        EBONY,
        from_start(),
        Some(both_sides(secs(60), Duration::ZERO)),
        &[
            ("e2e4", secs(1), Some(secs(59))),
            ("e7e5", secs(2), None),
            ("g1f3", secs(3), Some(secs(56))),
        ],
        GameResult::WhiteWins,
        Reason::NoMove,
    );
    assert_reads_back("mixed_left", &game);
}

// 9. Reading does not change what is kept: the games read twice are the same games.
#[test]
fn reading_the_games_twice_gives_the_same_games() {
    let folder = TestFolder::new("read_twice");
    let games = [small_timed_game(), small_game_without_clocks()];
    let mut store = open(&folder.db());
    save_all(&mut store, &games);

    let first = kept_in(&store);
    let second = kept_in(&store);

    assert_same_games(&first, &games);
    assert_same_games(&second, &games);
}

// ---------- several games, their order, and opening the file again ----------

// 10. Several different games come back in the order they were saved.
#[test]
fn several_games_come_back_in_the_order_they_were_saved() {
    let folder = TestFolder::new("order");
    // not in the order of their names or numbers, so only the order of saving explains the answer
    let games = [
        numbered(5),
        small_game_without_clocks(),
        numbered(2),
        small_timed_game(),
        numbered(9),
        numbered(1),
    ];
    let mut store = open(&folder.db());
    save_all(&mut store, &games);

    assert_same_games(&kept_in(&store), &games);
}

// 11. The games are read between the saves too: after every save, all games so far, in order.
#[test]
fn after_every_save_the_store_gives_all_games_so_far() {
    let folder = TestFolder::new("growing");
    let games = [numbered(3), numbered(1), numbered(2), numbered(4)];
    let mut store = open(&folder.db());
    let match_id = the_match(&mut store);

    for count in 1..=games.len() {
        store
            .save_game(match_id, &games[count - 1])
            .expect("the game must be saved");
        assert_same_games(&kept_in(&store), &games[..count]);
    }
}

// 12. The rows have the ids 1, 2, 3 ... in the order of saving.
#[test]
fn the_ids_count_from_1_in_the_order_of_saving() {
    let folder = TestFolder::new("ids");
    let file = folder.db();
    save_into(&file, &[numbered(7), numbered(3), numbered(5), numbered(1)]);

    let rows = saved_rows(&file);

    let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, [1, 2, 3, 4]);
    let whites: Vec<&str> = rows.iter().map(|row| row.white.as_str()).collect();
    assert_eq!(whites, ["white 7", "white 3", "white 5", "white 1"]);
}

// 13. The games are still there after the store is dropped and the file is opened again.
#[test]
fn games_are_still_there_after_the_file_is_opened_again() {
    let folder = TestFolder::new("reopen");
    let file = folder.db();
    let games = [small_timed_game(), small_game_without_clocks(), numbered(4)];
    {
        let mut store = open(&file);
        save_all(&mut store, &games);
    }

    let store = open(&file);

    assert_same_games(&kept_in(&store), &games);
}

// 14. A game saved after the file was opened again comes after the old ones, with the next id,
//     and all of them are there when the file is opened a third time.
#[test]
fn a_game_saved_after_reopening_comes_after_the_old_ones() {
    let folder = TestFolder::new("reopen_and_save");
    let file = folder.db();
    let games = [numbered(8), numbered(6), numbered(7), numbered(1)];
    save_into(&file, &games[..2]);

    {
        let mut store = open(&file);
        save_all(&mut store, &games[2..3]);
        assert_same_games(&kept_in(&store), &games[..3]);
    }
    save_into(&file, &games[3..]);

    assert_same_games(&read_from(&file), &games);
    let ids: Vec<i64> = saved_rows(&file).iter().map(|row| row.id).collect();
    assert_eq!(ids, [1, 2, 3, 4]);
}

// 15. Opening a database that has games, and closing it again, changes nothing in it.
#[test]
fn opening_a_database_again_does_not_change_its_games() {
    let folder = TestFolder::new("reopen_unchanged");
    let file = folder.db();
    save_into(&file, &[small_timed_game(), small_game_without_clocks()]);
    let before = saved_rows(&file);

    drop(open(&file));
    drop(open(&file));

    assert_eq!(saved_rows(&file), before);
}

// 16. The same game saved twice is kept twice.
#[test]
fn the_same_game_saved_twice_is_kept_twice() {
    let folder = TestFolder::new("twice");
    let file = folder.db();
    let game = small_timed_game();
    {
        let mut store = open(&file);
        let match_id = the_match(&mut store);
        store
            .save_game(match_id, &game)
            .expect("the first save must work");
        store
            .save_game(match_id, &game)
            .expect("the second save must work");
        let kept = kept_in(&store);
        assert_eq!(kept.len(), 2, "both saves are kept");
        assert_same_game(&kept[0], &game, "the first save");
        assert_same_game(&kept[1], &game, "the second save");
    }

    let ids: Vec<i64> = saved_rows(&file).iter().map(|row| row.id).collect();
    assert_eq!(ids, [1, 2]);
}

// 17. Saving a game does not change the games saved before it: their rows are the same text
//     before and after, and they read back the same.
#[test]
fn saving_a_game_does_not_change_the_games_saved_before_it() {
    let folder = TestFolder::new("earlier_unchanged");
    let file = folder.db();
    let earlier = [small_timed_game(), small_game_without_clocks(), numbered(3)];
    save_into(&file, &earlier);
    let rows_before = saved_rows(&file);
    assert_eq!(rows_before.len(), 3);

    // later games that share names and moves with the earlier ones, and one without clocks
    save_into(
        &file,
        &[numbered(3), small_game_without_clocks(), numbered(11)],
    );

    let rows_after = saved_rows(&file);
    assert_eq!(rows_after.len(), 6);
    assert_eq!(&rows_after[..3], &rows_before[..]);
    let kept = read_from(&file);
    assert_same_games(&kept[..3], &earlier);
}

// 18. A game that the arena played reads back as `play_game` returned it, with the times
//     that were really measured: with clocks and without.
#[test]
fn a_game_played_by_the_arena_is_kept_as_it_was_returned() {
    let folder = TestFolder::new("played");
    let file = folder.db();
    let time_controls = [
        Some(TimeControl::new(
            side(secs(10), ms(100)),
            side(secs(5), ms(200)),
            ms(50),
        )),
        None,
    ];
    let mut returned = Vec::new();
    {
        let mut store = open(&file);
        for time_control in time_controls {
            let mut white = Scripted::plays(IVORY, &["f2f3", "g2g4"]);
            let mut black = Scripted::plays(EBONY, &["e7e5", "d8h4"]);
            let record = play_game(&mut white, &mut black, &from_start(), time_control)
                .expect("the game must end with a record");
            assert_eq!(record.reason(), Reason::Checkmate);
            assert_eq!(record.moves().len(), 4);
            returned.push(record);
        }
        save_all(&mut store, &returned);
        assert_same_games(&kept_in(&store), &returned);
    }

    assert_same_games(&read_from(&file), &returned);
}

// ---------- openings ----------

// 19. An opening from a position that is not the start position reads back with that position:
//     Black to move, some castling rights, both move counters, and moves played from it.
#[test]
fn an_opening_from_another_position_reads_back() {
    let folder = TestFolder::new("other_position");
    let file = folder.db();
    let game = record(
        IVORY,
        EBONY,
        opening(MIDDLE_OF_A_GAME, &["a8a2", "h1h7"]),
        Some(both_sides(secs(60), Duration::ZERO)),
        &with_clocks(&["h8h7", "a1a2"]),
        GameResult::Draw,
        Reason::InsufficientMaterial,
    );
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_same_games(&kept, std::slice::from_ref(&game));
    assert_eq!(kept[0].opening().start().to_fen(), MIDDLE_OF_A_GAME);
    assert_eq!(texts(kept[0].opening().moves()), ["a8a2", "h1h7"]);
    assert_eq!(only_row(&file).start, MIDDLE_OF_A_GAME);
}

// 20. An opening with no moves reads back with no moves: from the start position and from
//     another position, with played moves after it.
#[test]
fn an_opening_with_no_moves_reads_back_with_no_moves() {
    let folder = TestFolder::new("opening_no_moves");
    let file = folder.db();
    let games = [
        record(
            IVORY,
            EBONY,
            from_start(),
            None,
            &without_clocks(&["e2e4", "e7e5", "g1f3"]),
            GameResult::WhiteWins,
            Reason::NoMove,
        ),
        record(
            IVORY,
            EBONY,
            opening(MIDDLE_OF_A_GAME, &[]),
            Some(both_sides(secs(60), secs(1))),
            &with_clocks(&["e8c8", "e1g1"]),
            GameResult::BlackWins,
            Reason::NoMove,
        ),
    ];
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    assert!(kept[0].opening().moves().is_empty());
    assert!(kept[1].opening().moves().is_empty());
    assert_eq!(kept[0].opening().start().to_fen(), START_FEN);
    assert_eq!(kept[1].opening().start().to_fen(), MIDDLE_OF_A_GAME);
    assert_eq!(texts(&played(&kept[1])), ["e8c8", "e1g1"]);
}

// 21. A start position that has an en passant square reads back with it, and the capture onto
//     that square is the opening's first move.
#[test]
fn a_start_position_with_an_en_passant_square_reads_back() {
    let folder = TestFolder::new("start_en_passant");
    let file = folder.db();
    let game = record(
        IVORY,
        EBONY,
        opening(EN_PASSANT_AT_ONCE, &["e5d6"]),
        None,
        &without_clocks(&["e8d7"]),
        GameResult::Draw,
        Reason::InsufficientMaterial,
    );
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_same_games(&kept, std::slice::from_ref(&game));
    assert_eq!(kept[0].opening().start().to_fen(), EN_PASSANT_AT_ONCE);
    assert_eq!(only_row(&file).start, EN_PASSANT_AT_ONCE);
}

// 22. A long opening of 16 half-moves followed by played moves reads back: the 16 moves are the
//     opening's, the six after them the played ones.
#[test]
fn a_long_opening_followed_by_played_moves_reads_back() {
    let folder = TestFolder::new("long_opening");
    let file = folder.db();
    let game = record(
        IVORY,
        EBONY,
        opening(START_FEN, &RUY_LOPEZ),
        Some(both_sides(secs(120), secs(1))),
        &with_clocks(&AFTER_THE_RUY_LOPEZ),
        GameResult::BlackWins,
        Reason::Timeout,
    );
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_same_games(&kept, std::slice::from_ref(&game));
    assert_eq!(texts(kept[0].opening().moves()), RUY_LOPEZ);
    assert_eq!(texts(&played(&kept[0])), AFTER_THE_RUY_LOPEZ);
    let row = only_row(&file);
    assert_eq!(row.opening, RUY_LOPEZ.join(" "));
    assert_eq!(row.start, START_FEN);
}

// ---------- results and reasons ----------

// 23. Every result with every reason reads back as itself: 24 games in one database.
#[test]
fn every_result_with_every_reason_reads_back_as_itself() {
    let folder = TestFolder::new("results_reasons");
    let file = folder.db();
    let mut games = Vec::new();
    for (result, _) in RESULT_TEXTS {
        for (reason, _) in REASON_TEXTS {
            games.push(record(
                IVORY,
                EBONY,
                opening(START_FEN, &["e2e4"]),
                None,
                &without_clocks(&["e7e5"]),
                result,
                reason,
            ));
        }
    }
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    let mut place = 0;
    for (result, _) in RESULT_TEXTS {
        for (reason, _) in REASON_TEXTS {
            assert_eq!(kept[place].result(), result, "game {}", place + 1);
            assert_eq!(kept[place].reason(), reason, "game {}", place + 1);
            place += 1;
        }
    }
}

// 24. Every result and every reason is saved as its written-down text.
#[test]
fn every_result_and_every_reason_is_saved_as_its_text() {
    let folder = TestFolder::new("result_reason_texts");
    let file = folder.db();
    let mut games = Vec::new();
    let mut expected = Vec::new();
    for (result, result_text) in RESULT_TEXTS {
        for (reason, reason_text) in REASON_TEXTS {
            games.push(record(
                IVORY,
                EBONY,
                from_start(),
                None,
                &[],
                result,
                reason,
            ));
            expected.push((result_text.to_string(), reason_text.to_string()));
        }
    }
    save_into(&file, &games);

    let written: Vec<(String, String)> = saved_rows(&file)
        .into_iter()
        .map(|row| (row.result, row.reason))
        .collect();

    assert_eq!(written, expected);
}

// ---------- promotions, castling and en passant ----------

// 25. Promotions read back, in the opening and in the played moves: to every piece, by a step
//     ahead and by a capture, for White and for Black.
#[test]
fn promotions_in_the_opening_and_in_the_played_moves_read_back() {
    let folder = TestFolder::new("promotions");
    let file = folder.db();
    let opening_moves = ["c7c8n", "c2b1q", "h7g8r", "f2f1b"];
    let played_moves = ["f7f8q", "h2g1n", "a7b8b", "a2a1r"];
    let game = record(
        IVORY,
        EBONY,
        opening(PAWNS_BEFORE_PROMOTION, &opening_moves),
        Some(both_sides(secs(100), secs(1))),
        &with_clocks(&played_moves),
        GameResult::Draw,
        Reason::FiftyMoves,
    );
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_same_games(&kept, std::slice::from_ref(&game));
    assert_eq!(texts(kept[0].opening().moves()), opening_moves);
    assert_eq!(texts(&played(&kept[0])), played_moves);
    let row = only_row(&file);
    assert_eq!(row.opening, "c7c8n c2b1q h7g8r f2f1b");
    assert_eq!(
        row.moves,
        "f7f8q 0.1 100, h2g1n 0.2 99, a7b8b 0.3 98, a2a1r 0.4 97"
    );
}

// 26. Castling reads back among the opening's moves: to the king's side and to the queen's side,
//     for White and for Black.
#[test]
fn castling_in_the_opening_reads_back() {
    let folder = TestFolder::new("castling_opening");
    let file = folder.db();
    let games = [
        record(
            IVORY,
            EBONY,
            opening(BOTH_CAN_CASTLE, &["e1g1", "e8c8"]),
            None,
            &without_clocks(&["a2a3", "h7h6"]),
            GameResult::Draw,
            Reason::Repetition,
        ),
        record(
            IVORY,
            EBONY,
            opening(BOTH_CAN_CASTLE, &["e1c1", "e8g8"]),
            None,
            &without_clocks(&["h2h3", "a7a6"]),
            GameResult::Draw,
            Reason::Repetition,
        ),
    ];
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    assert_eq!(texts(kept[0].opening().moves()), ["e1g1", "e8c8"]);
    assert_eq!(texts(kept[1].opening().moves()), ["e1c1", "e8g8"]);
}

// 27. Castling reads back among the played moves: to the king's side and to the queen's side,
//     for White and for Black, with moves after it that need the rook where castling put it.
#[test]
fn castling_in_the_played_moves_reads_back() {
    let folder = TestFolder::new("castling_played");
    let file = folder.db();
    let games = [
        record(
            IVORY,
            EBONY,
            opening(BOTH_CAN_CASTLE, &[]),
            Some(both_sides(secs(100), Duration::ZERO)),
            &with_clocks(&["e1g1", "e8c8", "f1e1", "d8e8"]),
            GameResult::Draw,
            Reason::Repetition,
        ),
        record(
            IVORY,
            EBONY,
            opening(BOTH_CAN_CASTLE, &["a2a3", "a7a6"]),
            None,
            &without_clocks(&["e1c1", "e8g8", "d1e1", "f8e8"]),
            GameResult::Draw,
            Reason::Repetition,
        ),
    ];
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    assert_eq!(texts(&played(&kept[0])), ["e1g1", "e8c8", "f1e1", "d8e8"]);
    assert_eq!(texts(&played(&kept[1])), ["e1c1", "e8g8", "d1e1", "f8e8"]);
}

// 28. En passant reads back: White's capture among the opening's moves and Black's among the
//     played moves.
#[test]
fn en_passant_in_the_opening_and_in_the_played_moves_reads_back() {
    let folder = TestFolder::new("en_passant");
    let file = folder.db();
    let game = record(
        IVORY,
        EBONY,
        opening(PAWNS_BEFORE_EN_PASSANT, &["d7d5", "e5d6"]),
        Some(both_sides(secs(100), Duration::ZERO)),
        &with_clocks(&["e8d7", "c2c4", "d4c3"]),
        GameResult::Draw,
        Reason::InsufficientMaterial,
    );
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_same_games(&kept, std::slice::from_ref(&game));
    assert_eq!(texts(kept[0].opening().moves()), ["d7d5", "e5d6"]);
    assert_eq!(texts(&played(&kept[0])), ["e8d7", "c2c4", "d4c3"]);
}

// ---------- names ----------

// 29. Names with single and double quotes, spaces, commas, other alphabets and text that looks
//     like SQL read back as they are, and are written in the file as they are.
#[test]
fn names_with_quotes_commas_spaces_and_other_alphabets_read_back() {
    let folder = TestFolder::new("names");
    let file = folder.db();
    let names = [
        ("O'Brien", "the \"Rook\" engine"),
        ("'", "\""),
        ("''quoted''", "\"\"quoted\"\""),
        ("  spaces  around  ", "one, two, three"),
        ("e2e4 1 2, e7e5 3 4", "1-0"),
        ("Zoë Müller", "שחמט"),
        ("Ψυχή", "棋手 一号"),
        ("Robert'); DROP TABLE games;--", "NULL"),
        ("100% ?1 :name @x $y", "back\\slash"),
    ];
    let games: Vec<GameRecord> = names
        .iter()
        .map(|(white, black)| game_of(white, black))
        .collect();
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    let rows = saved_rows(&file);
    assert_eq!(rows.len(), names.len(), "every game has its row");
    for (place, (white, black)) in names.iter().enumerate() {
        assert_eq!(kept[place].white(), *white, "game {}", place + 1);
        assert_eq!(kept[place].black(), *black, "game {}", place + 1);
        assert_eq!(rows[place].white, *white, "row {}", place + 1);
        assert_eq!(rows[place].black, *black, "row {}", place + 1);
    }
}

// 30. An empty name reads back empty: White's, Black's, and both.
#[test]
fn an_empty_name_reads_back_empty() {
    let folder = TestFolder::new("empty_names");
    let file = folder.db();
    let games = [game_of("", EBONY), game_of(IVORY, ""), game_of("", "")];
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    assert_eq!(kept[0].white(), "");
    assert_eq!(kept[0].black(), EBONY);
    assert_eq!(kept[1].white(), IVORY);
    assert_eq!(kept[1].black(), "");
    assert_eq!(kept[2].white(), "");
    assert_eq!(kept[2].black(), "");
    let rows = saved_rows(&file);
    assert_eq!(rows[2].white, "", "an empty name is empty text in the file");
    assert_eq!(rows[2].black, "", "an empty name is empty text in the file");
}

// 31. The two names are not mixed up: a game and the same game with the names swapped read back
//     each with its own.
#[test]
fn the_names_of_white_and_black_are_not_mixed_up() {
    let folder = TestFolder::new("names_sides");
    let file = folder.db();
    let games = [game_of(IVORY, EBONY), game_of(EBONY, IVORY)];
    save_into(&file, &games);

    let kept = read_from(&file);

    assert_same_games(&kept, &games);
    assert_eq!((kept[0].white(), kept[0].black()), (IVORY, EBONY));
    assert_eq!((kept[1].white(), kept[1].black()), (EBONY, IVORY));
}

// ---------- times ----------

// 32. A different time and increment for White and for Black, and a margin that is not zero,
//     read back each in its own place.
#[test]
fn different_clocks_for_white_and_black_and_a_margin_read_back() {
    let folder = TestFolder::new("uneven_clocks");
    let file = folder.db();
    let time_control = TimeControl::new(side(secs(300), secs(3)), side(secs(45), ms(700)), ms(25));
    let game = game_with_times(time_control, secs(4), secs(299));
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_same_games(&kept, std::slice::from_ref(&game));
    let control = kept[0]
        .time_control()
        .expect("a timed game has its time control");
    assert_eq!(control.white().time(), secs(300));
    assert_eq!(control.white().increment(), secs(3));
    assert_eq!(control.black().time(), secs(45));
    assert_eq!(control.black().increment(), ms(700));
    assert_eq!(control.margin(), ms(25));
    assert_eq!(
        only_row(&file).time_control.as_deref(),
        Some("300+3 45+0.7 0.025")
    );
}

// 33. Times with fractions down to one nanosecond read back exactly: in the time control, in
//     the time a move took and in what was left after it.
#[test]
fn times_down_to_one_nanosecond_read_back_exactly() {
    let time_control = TimeControl::new(
        side(precise(1, 1), precise(0, 1)),
        side(precise(0, 999_999_999), precise(0, 123_456_789)),
        precise(0, 1),
    );
    let game = record(
        IVORY,
        EBONY,
        from_start(),
        Some(time_control),
        &[
            ("e2e4", precise(0, 1), Some(precise(1, 1))),
            (
                "e7e5",
                precise(0, 999_999_999),
                Some(precise(0, 123_456_789)),
            ),
            (
                "g1f3",
                precise(0, 100_000_001),
                Some(precise(0, 900_000_001)),
            ),
            ("b8c6", precise(0, 10), Some(precise(0, 246_913_568))),
            ("f1c4", precise(0, 900_000_000), Some(precise(0, 2))),
            ("g8f6", precise(0, 1_000), Some(precise(0, 370_369_357))),
        ],
        GameResult::WhiteWins,
        Reason::Timeout,
    );
    assert_reads_back("nanoseconds", &game);
}

// 34. A time of zero reads back as zero: a clock of zero, an increment of zero, a margin of
//     zero, a move that took no time, and nothing left after a move, which is not the same as a
//     game without clocks.
#[test]
fn a_time_of_zero_reads_back_as_zero() {
    let folder = TestFolder::new("zero");
    let file = folder.db();
    let nothing = both_sides(Duration::ZERO, Duration::ZERO);
    let game = game_with_times(nothing, Duration::ZERO, Duration::ZERO);
    save_into(&file, std::slice::from_ref(&game));

    let kept = read_from(&file);

    assert_same_games(&kept, std::slice::from_ref(&game));
    assert_eq!(kept[0].time_control(), Some(nothing));
    assert_eq!(kept[0].moves()[0].used(), Duration::ZERO);
    assert_eq!(
        kept[0].moves()[0].left(),
        Some(Duration::ZERO),
        "nothing left is zero, not no clock"
    );
    let row = only_row(&file);
    assert_eq!(row.time_control.as_deref(), Some("0+0 0+0 0"));
    assert_eq!(row.moves, "e2e4 0 0");
}

// 35. Very long times read back exactly, to the nanosecond: clocks of many hours, a move that
//     took a day, and hundreds of hours left.
#[test]
fn very_long_times_read_back_exactly() {
    let time_control = TimeControl::new(
        side(precise(3_596_400, 123_456_789), secs(3_600)),
        side(secs(360_000), precise(7_200, 1)),
        secs(86_400),
    );
    let game = record(
        IVORY,
        EBONY,
        from_start(),
        Some(time_control),
        &[
            (
                "e2e4",
                precise(86_399, 999_999_999),
                Some(precise(3_513_600, 123_456_790)),
            ),
            ("e7e5", secs(86_400), Some(precise(280_800, 1))),
            (
                "g1f3",
                precise(100_000, 1),
                Some(precise(3_417_200, 123_456_789)),
            ),
        ],
        GameResult::Draw,
        Reason::FiftyMoves,
    );
    assert_reads_back("long_times", &game);
}

// 36. Seconds are written as whole seconds, and a fraction only when there is one, without zeros
//     at its end: in the time control, in the time used and in the time left.
#[test]
fn seconds_are_written_without_zeros_at_the_end_of_the_fraction() {
    let folder = TestFolder::new("seconds_text");
    let file = folder.db();
    let table = [
        (secs(120), "120"),
        (Duration::ZERO, "0"),
        (ms(3_120), "3.12"),
        (ms(500), "0.5"),
        (precise(0, 1), "0.000000001"),
        (secs(1), "1"),
        (secs(10), "10"),
        (secs(100), "100"),
        (ms(100), "0.1"),
        (ms(10), "0.01"),
        (ms(1), "0.001"),
        (ms(1_050), "1.05"),
        (ms(20_030), "20.03"),
        (ms(5_500), "5.5"),
        (precise(0, 123_456_789), "0.123456789"),
        (precise(0, 999_999_999), "0.999999999"),
        (precise(0, 120_000_000), "0.12"),
        (precise(7, 1_000), "7.000001"),
        (precise(1, 1), "1.000000001"),
        (precise(10, 10), "10.00000001"),
        (secs(360_000), "360000"),
        (precise(3_596_400, 123_456_789), "3596400.123456789"),
    ];
    let games: Vec<GameRecord> = table
        .iter()
        .map(|&(time, _)| {
            let time_control = TimeControl::new(side(time, time), side(time, time), time);
            game_with_times(time_control, time, time)
        })
        .collect();
    save_into(&file, &games);

    let rows = saved_rows(&file);

    assert_eq!(rows.len(), table.len(), "every game has its row");
    for (row, (time, text)) in rows.iter().zip(table) {
        assert_eq!(
            row.time_control.as_deref(),
            Some(format!("{text}+{text} {text}+{text} {text}").as_str()),
            "the time control of {time:?}"
        );
        assert_eq!(
            row.moves,
            format!("e2e4 {text} {text}"),
            "the played move of {time:?}"
        );
    }
    // and each of them reads back as the time it was
    assert_same_games(&read_from(&file), &games);
}

// ---------- the saved row, column by column ----------

// 37. A small timed game is saved as exactly the written-down text.
#[test]
fn a_timed_game_is_saved_as_the_written_down_text() {
    let folder = TestFolder::new("row_timed");
    let file = folder.db();
    save_into(&file, &[small_timed_game()]);

    let row = only_row(&file);

    assert_eq!(
        row,
        SavedRow {
            id: 1,
            match_id: 1,
            white: IVORY.to_string(),
            black: EBONY.to_string(),
            time_control: Some("120+1 60+0.5 0.05".to_string()),
            start: START_FEN.to_string(),
            opening: "e2e4 e7e5".to_string(),
            moves: "g1f3 3.12 117.88, b8c6 0.5 60, f1c4 0 118.88".to_string(),
            result: "1-0".to_string(),
            reason: "timeout".to_string(),
        }
    );
}

// 38. A game without clocks is saved with no time control (NULL) and entries of two parts, the
//     move and the time it took; an opening without moves is empty text.
#[test]
fn a_game_without_clocks_is_saved_with_no_time_control_and_two_part_entries() {
    let folder = TestFolder::new("row_no_clocks");
    let file = folder.db();
    save_into(&file, &[small_timed_game(), small_game_without_clocks()]);

    let rows = saved_rows(&file);

    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[1],
        SavedRow {
            id: 2,
            match_id: 1,
            white: "Random".to_string(),
            black: "Engine A".to_string(),
            time_control: None,
            start: START_FEN.to_string(),
            opening: String::new(),
            moves: "f2f3 0.000000001, e7e5 2, g2g4 0.25, d8h4 1.5".to_string(),
            result: "0-1".to_string(),
            reason: "checkmate".to_string(),
        }
    );
}

// 39. A game in which no move was played is saved with empty text for its moves, with clocks
//     and without. A single played move is one entry with no separator.
#[test]
fn a_game_with_no_played_moves_is_saved_with_empty_moves() {
    let folder = TestFolder::new("row_no_moves");
    let file = folder.db();
    let games = [
        record(
            IVORY,
            EBONY,
            opening(START_FEN, &["e2e4"]),
            Some(both_sides(secs(120), secs(1))),
            &[],
            GameResult::Draw,
            Reason::Stalemate,
        ),
        record(
            IVORY,
            EBONY,
            from_start(),
            None,
            &[],
            GameResult::WhiteWins,
            Reason::IllegalMove,
        ),
        record(
            IVORY,
            EBONY,
            from_start(),
            None,
            &[("e2e4", secs(7), None)],
            GameResult::WhiteWins,
            Reason::NoMove,
        ),
    ];
    save_into(&file, &games);

    let rows = saved_rows(&file);

    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].moves, "");
    assert_eq!(rows[0].opening, "e2e4");
    assert_eq!(rows[0].time_control.as_deref(), Some("120+1 120+1 0"));
    assert_eq!(rows[0].result, "1/2-1/2");
    assert_eq!(rows[0].reason, "stalemate");
    assert_eq!(rows[1].moves, "");
    assert_eq!(rows[1].opening, "");
    assert_eq!(rows[1].time_control, None);
    assert_eq!(rows[1].reason, "illegal move");
    assert_eq!(rows[2].moves, "e2e4 7");
    assert_eq!(rows[2].reason, "no move");
}

// ---------- folders and files ----------

// 40. The folder of the file does not exist yet: it is created, and the database works in it.
#[test]
fn a_missing_folder_is_created() {
    let folder = TestFolder::new("missing_folder");
    let file = folder.join("data").join(DB_NAME);
    assert!(!folder.join("data").exists());
    let game = small_timed_game();

    save_into(&file, std::slice::from_ref(&game));

    assert!(file.is_file(), "the database file must exist");
    assert_same_games(&read_from(&file), std::slice::from_ref(&game));
}

// 41. The same two and three levels deep: every missing folder of the path is created.
#[test]
fn missing_folders_several_levels_deep_are_created() {
    let folder = TestFolder::new("missing_folders_deep");
    let two = folder.join("data").join("matches").join(DB_NAME);
    let three = folder.join("a").join("b").join("c").join("deep.db");
    assert!(!folder.join("data").exists());
    assert!(!folder.join("a").exists());
    let game = small_game_without_clocks();

    save_into(&two, std::slice::from_ref(&game));
    save_into(&three, std::slice::from_ref(&game));

    assert!(two.is_file(), "the database file must exist");
    assert!(three.is_file(), "the database file must exist");
    assert_same_games(&read_from(&two), std::slice::from_ref(&game));
    assert_same_games(&read_from(&three), std::slice::from_ref(&game));
}

// 42. Two database files in the same folder do not share their games.
#[test]
fn two_database_files_keep_their_own_games() {
    let folder = TestFolder::new("two_files");
    let first = folder.join("first.db");
    let second = folder.join("second.db");
    save_into(&first, &[numbered(1), numbered(2)]);
    save_into(&second, &[numbered(3)]);

    assert_same_games(&read_from(&first), &[numbered(1), numbered(2)]);
    assert_same_games(&read_from(&second), &[numbered(3)]);
}

// 43. The file exists and is not a database: opening it is an error that starts with
//     `storage: `, for a short text and for a long one, and the file is left as it was.
#[test]
fn a_file_that_is_not_a_database_is_an_error() {
    let folder = TestFolder::new("not_a_database");
    let contents = [
        "this is plain text, not a database\n".to_string(),
        "[Event \"?\"]\n\n1. e4 e5 2. Nf3 Nc6 1/2-1/2\n\n".repeat(200),
    ];
    for (place, content) in contents.iter().enumerate() {
        let file = folder.join(&format!("notes_{place}.txt"));
        fs::write(&file, content).unwrap();

        let error = open_error(&file);

        assert_storage_error_text(&error);
        assert_eq!(
            &fs::read_to_string(&file).unwrap(),
            content,
            "the file must be left as it was"
        );
    }
}

// 44. The path is a folder: opening it is an error that starts with `storage: `, and the folder
//     is still a folder.
#[test]
fn a_path_that_is_a_folder_is_an_error() {
    let folder = TestFolder::new("is_a_folder");
    let inner = folder.join("games");
    fs::create_dir_all(&inner).unwrap();

    assert_storage_error_text(&open_error(folder.path()));
    assert_storage_error_text(&open_error(&inner));

    assert!(inner.is_dir(), "the folder must still be a folder");
}

// 45. A folder of the path cannot be created because a file with its name is in the way: an
//     error that starts with `storage: `, and that file is left as it was.
#[test]
fn a_folder_that_cannot_be_created_is_an_error() {
    let folder = TestFolder::new("folder_in_the_way");
    let in_the_way = folder.join("data");
    fs::write(&in_the_way, "a file, not a folder").unwrap();

    let error = open_error(&in_the_way.join(DB_NAME));

    assert_storage_error_text(&error);
    assert_eq!(
        fs::read_to_string(&in_the_way).unwrap(),
        "a file, not a folder"
    );
}

// 46. A database file that has no `games` table yet (format number 0) gets one: it opens with no
//     games, keeps the games saved in it, and has format number 2 afterwards.
#[test]
fn a_database_file_without_the_table_gets_it() {
    let folder = TestFolder::new("no_table");
    let file = folder.db();
    connect(&file)
        .execute_batch("CREATE TABLE notes (line TEXT); INSERT INTO notes VALUES ('hello');")
        .expect("the other table must be created");
    assert_eq!(format_number(&file), 0);
    let game = small_timed_game();

    {
        let mut store = open(&file);
        assert!(kept_in(&store).is_empty());
        save_all(&mut store, std::slice::from_ref(&game));
    }

    assert_same_games(&read_from(&file), std::slice::from_ref(&game));
    assert_eq!(format_number(&file), 2);
}

// 47. After an error on one path, a store on a good path works.
#[test]
fn a_store_opens_after_an_error_on_another_path() {
    let folder = TestFolder::new("after_error");
    let bad = folder.join("notes.txt");
    fs::write(&bad, "this is plain text, not a database\n").unwrap();
    let game = small_timed_game();

    assert_storage_error_text(&open_error(&bad));
    save_into(&folder.db(), std::slice::from_ref(&game));

    assert_same_games(&read_from(&folder.db()), std::slice::from_ref(&game));
}

// ---------- the format number ----------

// 48. A database with another format number is refused when it is opened, with an error that
//     starts with `storage: `: the older number 1, a higher number, a much higher one and a
//     negative one.
#[test]
fn a_database_with_another_format_number_is_refused() {
    let folder = TestFolder::new("other_format");
    for number in [1, 3, 99, 1_000_000, -1] {
        let file = folder.join(&format!("format_{number}.db"));
        save_into(&file, &[small_timed_game()]);
        set_format_number(&file, number);

        let error = open_error(&file);

        assert_storage_error_text(&error);
    }
}

// 49. A database that was refused for its format number is left as it was: the number and the
//     rows are the same afterwards.
#[test]
fn a_refused_database_is_left_as_it_was() {
    let folder = TestFolder::new("refused_unchanged");
    let file = folder.db();
    save_into(&file, &[small_timed_game(), small_game_without_clocks()]);
    set_format_number(&file, 3);
    let before = saved_rows(&file);

    assert_storage_error_text(&open_error(&file));

    assert_eq!(format_number(&file), 3);
    assert_eq!(saved_rows(&file), before);
}

// 50. A refused database opens again once its format number is 2 again, with all its games.
#[test]
fn a_database_opens_again_when_its_format_number_is_2_again() {
    let folder = TestFolder::new("format_back");
    let file = folder.db();
    let games = [small_timed_game(), small_game_without_clocks()];
    save_into(&file, &games);
    set_format_number(&file, 3);
    assert_storage_error_text(&open_error(&file));

    set_format_number(&file, 2);

    assert_same_games(&read_from(&file), &games);
}

// ---------- rows changed by hand ----------

// 51. The three good games of these tests read back before any row is changed, and changing a
//     row to the text it already has changes nothing: the checks below fail for their own value
//     only.
#[test]
fn the_three_good_games_read_back_when_no_row_is_damaged() {
    let folder = TestFolder::new("three_good");
    let file = folder.db();

    let answer = games_after_change(&file, 2, "moves", "g1f3 1 120, b8c6 2 119");

    let kept = answer.expect("the games must be read");
    assert_same_games(&kept, &three_good_games());
    let row = &saved_rows(&file)[1];
    assert_eq!(row.time_control.as_deref(), Some("120+1 120+1 0"));
    assert_eq!(row.opening, "e2e4 e7e5");
    assert_eq!(row.result, "1/2-1/2");
    assert_eq!(row.reason, "repetition");
}

// 52. A result that is not one of the three is an error that names the game.
#[test]
fn an_unknown_result_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_result",
        "result",
        &["2-0", "", "white", "draw", "*", "½-½", "1-0 0-1"],
    );
}

// 53. A reason that is not one of the eight is an error that names the game.
#[test]
fn an_unknown_reason_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_reason",
        "reason",
        &["resignation", "", "mate", "fifty_moves", "time out", "שחמט"],
    );
}

// 54. A start that is not a FEN is an error that names the game: text that is no FEN at all,
//     empty text, a FEN with a wrong field, and a board without kings.
#[test]
fn a_start_that_is_not_a_fen_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_start",
        "start",
        &[
            "not a fen",
            "",
            "startpos",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR x KQkq - 0 1",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1",
            "8/8/8/8/8/8/8/8 w - - 0 1",
        ],
    );
}

// 55. An opening move that is not a legal move where it is played is an error that names the
//     game: a move the piece cannot make, the other side's move, a move from an empty square,
//     and text that is no move.
#[test]
fn an_opening_move_that_is_not_legal_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_opening",
        "opening",
        &[
            "e2e5 e7e5",
            "e2e4 e7e4",
            "e7e5 e2e4",
            "e2e4 e2e4",
            "e2e4 hello",
            "e2e4,e7e5",
            "e2e4q e7e5",
            "1. e4 e5",
        ],
    );
}

// 56. A played move that is not a legal move where it is played is an error that names the game.
#[test]
fn a_played_move_that_is_not_legal_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_played_move",
        "moves",
        &[
            "g1f4 1 120, b8c6 2 119",
            "g1f3 1 120, b8c7 2 119",
            "g1f3 1 120, g1f3 2 119",
            "zzzz 1 120, b8c6 2 119",
            "g1f3q 1 120, b8c6 2 119",
            "Nf3 1 120, Nc6 2 119",
            "g1f3 1 120, b8c6 2 119, e1g1 3 118",
        ],
    );
}

// 57. The moves are legal only where they are played: after the row's opening or start was
//     changed to another good one, a move that does not fit it any more is an error that names
//     the game.
#[test]
fn a_move_that_is_not_legal_after_a_changed_opening_or_start_is_an_error() {
    // after `e2e4` alone it is Black's turn, so the played `g1f3` is not legal
    assert_refused(
        "opening_no_longer_fits",
        "opening",
        &["e2e4", "e2e4 e7e5 g1f3"],
    );
    // with only the kings on the board the opening's `e2e4` is not legal
    assert_refused(
        "start_no_longer_fits",
        "start",
        &[ONLY_KINGS, MIDDLE_OF_A_GAME],
    );
}

// 58. A time that is not in the written-down format is an error that names the game: in the
//     time used and in the time left.
#[test]
fn a_time_that_is_not_in_the_format_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_time",
        "moves",
        &[
            "g1f3 abc 120, b8c6 2 119",
            "g1f3 1 abc, b8c6 2 119",
            "g1f3 -1 120, b8c6 2 119",
            "g1f3 1 -120, b8c6 2 119",
            "g1f3 1.2.3 120, b8c6 2 119",
            "g1f3 1,5 120, b8c6 2 119",
            "g1f3 1 120, b8c6 2s 119",
            "g1f3 1 120, b8c6 2 1:59",
            "g1f3 1e3 120, b8c6 2 119",
            "g1f3 1.0000000001 120, b8c6 2 119",
        ],
    );
}

// 59. Text that looks like a number but cannot be a time is an error that names the game, not a
//     panic: not-a-number, infinity, and a number far too large.
#[test]
fn a_time_that_cannot_be_a_time_is_an_error_and_not_a_panic() {
    assert_refused(
        "impossible_time",
        "moves",
        &[
            "g1f3 NaN 120, b8c6 2 119",
            "g1f3 1 NaN, b8c6 2 119",
            "g1f3 inf 120, b8c6 2 119",
            "g1f3 1 infinity, b8c6 2 119",
            "g1f3 99999999999999999999999999 120, b8c6 2 119",
            "g1f3 1 99999999999999999999999999.5, b8c6 2 119",
            "g1f3 1e400 120, b8c6 2 119",
        ],
    );
    assert_refused(
        "impossible_time_control",
        "time_control",
        &[
            "NaN+1 120+1 0",
            "120+inf 120+1 0",
            "99999999999999999999999999+1 120+1 0",
            "120+1 120+1 1e400",
        ],
    );
}

// 60. A time control that is not in the written-down format is an error that names the game.
#[test]
fn a_time_control_that_is_not_in_the_format_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_time_control",
        "time_control",
        &[
            "120+1 120+1",
            "120+1 120+1 0 0",
            "120+1",
            "120 120 0",
            "abc",
            "120+x 120+1 0",
            "120+1 x+1 0",
            "120+1 120+1 x",
            "120+1 120+1 -1",
            "120-1 120+1 0",
            "120+1+1 120+1 0",
            "120+ 120+1 0",
            "120+1,120+1,0",
            "2m+1s 2m+1s 0",
        ],
    );
}

// 61. An entry of the played moves with too few or too many parts is an error that names the
//     game: a move alone, a fourth part, an empty entry, and a separator without its space.
#[test]
fn an_entry_with_too_few_or_too_many_parts_is_an_error_that_names_the_game() {
    assert_refused(
        "bad_entry",
        "moves",
        &[
            "g1f3",
            "g1f3, b8c6",
            "g1f3 1 120, b8c6",
            "g1f3 1 120 5, b8c6 2 119",
            "g1f3 1 120, b8c6 2 119 0 0",
            "g1f3 1 120, , b8c6 2 119",
            "g1f3 1 120, b8c6 2 119, ",
            "g1f3 1 120,b8c6 2 119",
        ],
    );
}

// 62. The other rows being fine does not hide the damaged one, wherever it is: the first, one in
//     the middle and the last of five rows, each named by its own id.
#[test]
fn a_damaged_row_is_named_wherever_it_is_among_good_rows() {
    let folder = TestFolder::new("damaged_place");
    let games = [
        numbered(1),
        small_game_without_clocks(),
        numbered(3),
        small_timed_game(),
        numbered(5),
    ];
    for id in [1, 3, 5] {
        let file = folder.join(&format!("damaged_{id}.db"));
        save_into(&file, &games);
        change_row(&file, id, "result", "2-0");

        let answer = open(&file).games();

        assert_names_game(answer, id, "result = `2-0`");
    }
}

// 63. A database with a damaged row still opens, and a game can still be saved in it: only
//     reading the games is the error, before the save and after it.
#[test]
fn a_database_with_a_damaged_row_still_opens_and_still_takes_games() {
    let folder = TestFolder::new("damaged_save");
    let file = folder.db();
    save_into(&file, &three_good_games());
    change_row(&file, 2, "reason", "resignation");

    let mut store = open(&file);
    assert_names_game(store.games(), 2, "reason = `resignation`");
    let match_id = the_match(&mut store);
    store
        .save_game(match_id, &small_timed_game())
        .expect("a game must still be saved");
    assert_names_game(store.games(), 2, "reason = `resignation`");
    drop(store);

    assert_eq!(saved_rows(&file).len(), 4);
}

// 64. Once the damaged row has its old text again, all games are read again.
#[test]
fn the_games_are_read_again_when_the_row_is_repaired() {
    let folder = TestFolder::new("repaired");
    let file = folder.db();
    let answer = games_after_change(&file, 3, "moves", "g1f3 1 120, b8c6");
    assert_names_game(answer, 3, "moves = `g1f3 1 120, b8c6`");

    change_row(&file, 3, "moves", "g1f3 1 120, b8c6 2 119");

    assert_same_games(&read_from(&file), &three_good_games());
}
