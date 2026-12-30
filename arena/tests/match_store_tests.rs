//! # Matches in the SQLite database (arena, Jira B10: the `matches` table)
//!
//! **What is tested.** The match part of the `Store` contract, on `SqliteStore`.
//! - a match reads back as it was saved: type, engines, planned games, seed (none, 0, the
//!   largest one); names with quotes and other alphabets; an engine against itself;
//! - match ids count 1, 2, 3; game ids count from 1 over all matches, and `save_game` gives them;
//! - `match_games` gives only the games of its match, in saving order, also when several matches
//!   are saved in turns; `game` gives one game; `games` gives all games of all matches;
//! - an id that does not exist is an error, and a refused game is not kept;
//! - everything is still there after the file is opened again, and the ids go on;
//! - the database: the columns of `matches`, the `match_id` of `games`, format number 2; a file
//!   with format 1 is refused and left as it was.
//!
//! How a single game is written and read is tested in `sqlite_store_tests`.
//!
//! Run only these tests with `cargo test -p arena --test match_store_tests`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use arena::game::{SideTime, TimeControl};
use arena::openings::Opening;
use arena::sqlite_store::SqliteStore;
use arena::store::{
    GameId, GameRecord, GameResult, MatchId, MatchInfo, PlayedMove, Reason, Store, StoreError,
};
use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use rusqlite::Connection;
use rusqlite::types::Value;

/// Ids that no match and no game has in a store with fewer than 99 of them.
const UNKNOWN_IDS: [i64; 5] = [0, -1, 99, i64::MAX, i64::MIN];

/// The `games` table as format 1 had it, with one game in it.
const FORMAT_1: &str = "
    CREATE TABLE games (
        id           INTEGER PRIMARY KEY,
        white        TEXT NOT NULL,
        black        TEXT NOT NULL,
        time_control TEXT,
        start        TEXT NOT NULL,
        opening      TEXT NOT NULL,
        moves        TEXT NOT NULL,
        result       TEXT NOT NULL,
        reason       TEXT NOT NULL
    );
    INSERT INTO games (white, black, start, opening, moves, result, reason)
    VALUES ('Ivory', 'Ebony', 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1',
            '', 'e2e4 1', '1-0', 'no move');
    PRAGMA user_version = 1;";

// ---------- the test folder ----------

/// A folder of one test under the system's temporary folder, removed when the test ends.
struct TestFolder {
    path: PathBuf,
}

impl TestFolder {
    /// A new empty folder for the test called `test`.
    fn new(test: &str) -> TestFolder {
        let path = std::env::temp_dir().join(format!(
            "arena_match_store_tests_{}_{test}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the test folder must be created");
        TestFolder { path }
    }

    /// The path of the test's database file.
    fn db(&self) -> PathBuf {
        self.path.join("games.db")
    }
}

impl Drop for TestFolder {
    /// Removes the folder and everything in it.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

// ---------- matches and games ----------

/// A match of type `heu` with 6 games and seed 7 between the two engines.
fn heu(engine_a: &str, engine_b: &str) -> MatchInfo {
    MatchInfo::new("heu", engine_a, engine_b, 6, Some(7))
}

/// The legal move of `pos` written `text`.
fn legal(pos: &Position, text: &str) -> Move {
    let moves = legal_moves(&mut pos.clone());
    *moves
        .as_slice()
        .iter()
        .find(|mv| mv.to_string() == text)
        .unwrap_or_else(|| panic!("{text} must be legal in {}", pos.to_fen()))
}

/// Game number `n` of a test: `n` is in its names, its clocks and its times, so that no two
/// games are the same.
fn numbered(n: u64) -> GameRecord {
    let start = Position::from_fen(START_FEN).expect("the start position is a position");
    let first = legal(&start, "d2d4");
    let mut pos = start.clone();
    pos.make_move(first);
    let reply = legal(&pos, "g8f6");
    let side = SideTime::new(Duration::from_secs(60 + n), Duration::from_millis(n));
    GameRecord::new(
        &format!("white {n}"),
        &format!("black {n}"),
        Opening::new(start, vec![first]),
        Some(TimeControl::new(side, side, Duration::ZERO)),
        vec![PlayedMove::new(
            reply,
            Duration::from_millis(10 * n),
            Some(Duration::from_secs(n)),
        )],
        GameResult::BlackWins,
        Reason::NoMove,
    )
}

/// Checks that `kept` is the game `saved`.
fn assert_same_game(kept: &GameRecord, saved: &GameRecord) {
    assert_eq!(kept.white(), saved.white());
    assert_eq!(kept.black(), saved.black());
    assert!(kept.opening() == saved.opening(), "the opening must match");
    assert_eq!(kept.time_control(), saved.time_control());
    assert_eq!(kept.moves(), saved.moves());
    assert_eq!(kept.result(), saved.result());
    assert_eq!(kept.reason(), saved.reason());
}

/// Checks that `kept` is exactly the numbered games `numbers`, in this order.
fn assert_games(kept: &[GameRecord], numbers: &[u64]) {
    let names: Vec<&str> = kept.iter().map(GameRecord::white).collect();
    let expected: Vec<String> = numbers.iter().map(|n| format!("white {n}")).collect();
    assert_eq!(names, expected);
    for (game, &n) in kept.iter().zip(numbers) {
        assert_same_game(game, &numbered(n));
    }
}

// ---------- the store ----------

/// The store of the database file at `file`, which must open.
fn open(file: &Path) -> SqliteStore {
    SqliteStore::open(file).unwrap_or_else(|error| panic!("{} must open: {error}", file.display()))
}

/// Saves the match `info`, which must work.
fn add_match(store: &mut dyn Store, info: &MatchInfo) -> MatchId {
    store.new_match(info).expect("the match must be saved")
}

/// Saves the numbered game `n` in the match `id`, which must work.
fn add_game(store: &mut dyn Store, id: MatchId, n: u64) -> GameId {
    store
        .save_game(id, &numbered(n))
        .expect("the game must be saved")
}

/// Checks that `answer` is an error, with a text that says it is about the storage.
fn assert_error<T>(answer: Result<T, StoreError>, what: &str) {
    match answer {
        Ok(_) => panic!("{what} must be an error"),
        Err(error) => assert!(
            error.to_string().starts_with("storage: "),
            "{what}: {error}"
        ),
    }
}

/// Saves `info` in a new database, opens the file again and checks that it reads back equal.
fn assert_reads_back(test: &str, info: &MatchInfo) {
    let folder = TestFolder::new(test);
    let mut store = open(&folder.db());
    let id = add_match(&mut store, info);
    assert_eq!(store.match_info(id).as_ref(), Ok(info));
    drop(store);
    let kept = open(&folder.db())
        .match_info(id)
        .expect("the match is there");
    assert_eq!(kept.match_type(), info.match_type());
    assert_eq!(kept.engine_a(), info.engine_a());
    assert_eq!(kept.engine_b(), info.engine_b());
    assert_eq!(kept.games(), info.games());
    assert_eq!(kept.seed(), info.seed());
}

// ---------- the database itself ----------

/// The names of the columns of `table` in the database at `file`, sorted.
fn columns(file: &Path, table: &str) -> Vec<String> {
    let db = Connection::open(file).expect("the database must open");
    let mut query = db
        .prepare(&format!("PRAGMA table_info({table})"))
        .expect("the columns must be readable");
    let names = query
        .query_map([], |row| row.get::<_, String>("name"))
        .expect("the columns must be readable");
    let mut names: Vec<String> = names.map(|name| name.expect("a column name")).collect();
    names.sort();
    names
}

/// The one value that `query` gives in the database at `file`.
fn value(file: &Path, query: &str) -> Value {
    Connection::open(file)
        .expect("the database must open")
        .query_row(query, [], |row| row.get(0))
        .unwrap_or_else(|error| panic!("{query}: {error}"))
}

// ---------- a match reads back ----------

// 1. A match reads back with its type, both engines, its planned games and its seed.
#[test]
fn a_match_reads_back_as_it_was_saved() {
    assert_reads_back(
        "reads_back",
        &MatchInfo::new("rating", "ab", "stockfish1320", 200, Some(12345)),
    );
}

// 2. A match without a seed reads back without one: this is not the same as seed 0.
#[test]
fn a_match_without_a_seed_reads_back_without_one() {
    assert_reads_back("no_seed", &MatchInfo::new("1v1", "ab", "random", 1, None));
}

// 3. Seeds at the edges read back: 0, the last one a signed number holds, the next one, and the
//    largest of all.
#[test]
fn seeds_at_the_edges_read_back() {
    let edge = i64::MAX as u64;
    for (place, seed) in [0, 1, edge, edge + 1, u64::MAX - 1, u64::MAX]
        .into_iter()
        .enumerate()
    {
        assert_reads_back(
            &format!("seed_{place}"),
            &MatchInfo::new("heu", "ab", "random", 6, Some(seed)),
        );
    }
}

// 4. Names with quotes, SQL, spaces and other alphabets read back unchanged.
#[test]
fn names_with_quotes_and_other_alphabets_read_back() {
    let names = [
        "O'Neil \"the engine\"",
        "x'); DROP TABLE matches; --",
        "מנוע שחמט",
        "движок ♞ 棋",
        "  spaces, commas; and\ttabs ",
    ];
    for (place, name) in names.into_iter().enumerate() {
        assert_reads_back(
            &format!("names_{place}"),
            &MatchInfo::new(name, name, "random", 2, Some(1)),
        );
        assert_reads_back(
            &format!("names_b_{place}"),
            &MatchInfo::new("heu", "random", name, 2, Some(1)),
        );
    }
}

// 5. An engine can have a match against itself.
#[test]
fn an_engine_can_have_a_match_against_itself() {
    assert_reads_back("itself", &heu("ab", "ab"));
}

// ---------- ids ----------

// 6. Matches are numbered 1, 2, 3 in the order they are saved, each with its own facts.
#[test]
fn match_ids_count_from_1() {
    let folder = TestFolder::new("match_ids");
    let mut store = open(&folder.db());
    let infos = [heu("a", "b"), heu("c", "d"), heu("e", "f")];
    for (number, info) in (1..).zip(&infos) {
        assert_eq!(add_match(&mut store, info), MatchId::new(number));
    }
    for (number, info) in (1..).zip(&infos) {
        assert_eq!(store.match_info(MatchId::new(number)).as_ref(), Ok(info));
    }
}

// 7. The same match saved twice is two matches, and their games are kept apart.
#[test]
fn the_same_match_saved_twice_is_two_matches() {
    let folder = TestFolder::new("twice");
    let mut store = open(&folder.db());
    let first = add_match(&mut store, &heu("ab", "random"));
    let second = add_match(&mut store, &heu("ab", "random"));
    assert_ne!(first, second);
    add_game(&mut store, second, 1);
    assert_games(&store.match_games(first).unwrap(), &[]);
    assert_games(&store.match_games(second).unwrap(), &[1]);
}

// 8. Games are numbered from 1 over all matches, not anew in each match.
#[test]
fn game_ids_count_from_1_over_all_matches() {
    let folder = TestFolder::new("game_ids");
    let mut store = open(&folder.db());
    let first = add_match(&mut store, &heu("a", "b"));
    let second = add_match(&mut store, &heu("c", "d"));
    let ids = [
        add_game(&mut store, second, 1),
        add_game(&mut store, first, 2),
        add_game(&mut store, first, 3),
        add_game(&mut store, second, 4),
    ];
    assert_eq!(ids, [1, 2, 3, 4].map(GameId::new));
}

// ---------- the games of a match ----------

// 9. Games of three matches saved in turns: each match gives its own games only, in the order
//    they were saved.
#[test]
fn each_match_gives_only_its_own_games_in_saving_order() {
    let folder = TestFolder::new("in_turns");
    let mut store = open(&folder.db());
    let ids = [heu("a", "b"), heu("c", "d"), heu("e", "f")].map(|info| {
        store
            .new_match(&info)
            .expect("the match must be saved before its games")
    });
    for (n, place) in [(1, 2), (2, 0), (3, 1), (4, 0), (5, 2), (6, 1), (7, 0)] {
        add_game(&mut store, ids[place], n);
    }
    assert_games(&store.match_games(ids[0]).unwrap(), &[2, 4, 7]);
    assert_games(&store.match_games(ids[1]).unwrap(), &[3, 6]);
    assert_games(&store.match_games(ids[2]).unwrap(), &[1, 5]);
}

// 10. A match without games gives an empty list, not an error.
#[test]
fn a_match_without_games_gives_an_empty_list() {
    let folder = TestFolder::new("no_games");
    let mut store = open(&folder.db());
    let id = add_match(&mut store, &heu("a", "b"));
    assert_games(&store.match_games(id).unwrap(), &[]);
    assert_games(&store.games().unwrap(), &[]);
}

// 11. Each game can be read alone by the id it was saved under.
#[test]
fn a_game_can_be_read_alone_by_its_id() {
    let folder = TestFolder::new("one_game");
    let mut store = open(&folder.db());
    let first = add_match(&mut store, &heu("a", "b"));
    let second = add_match(&mut store, &heu("c", "d"));
    let saved = [
        (add_game(&mut store, first, 1), 1),
        (add_game(&mut store, second, 2), 2),
        (add_game(&mut store, first, 3), 3),
    ];
    for (id, n) in saved {
        assert_same_game(&store.game(id).unwrap(), &numbered(n));
    }
}

// 12. `games` still gives all games of all matches, in the order they were saved.
#[test]
fn all_games_of_all_matches_can_be_read() {
    let folder = TestFolder::new("all_games");
    let mut store = open(&folder.db());
    let first = add_match(&mut store, &heu("a", "b"));
    let second = add_match(&mut store, &heu("c", "d"));
    add_game(&mut store, second, 1);
    add_game(&mut store, first, 2);
    add_game(&mut store, second, 3);
    assert_games(&store.games().unwrap(), &[1, 2, 3]);
}

// ---------- ids that do not exist ----------

// 13. A match id that does not exist is an error when its facts or games are read.
#[test]
fn reading_an_unknown_match_is_an_error() {
    let folder = TestFolder::new("unknown_match");
    let mut store = open(&folder.db());
    assert_error(store.match_info(MatchId::new(1)), "a match of an empty one");
    assert_error(store.match_games(MatchId::new(1)), "games of an empty one");
    let id = add_match(&mut store, &heu("a", "b"));
    add_game(&mut store, id, 1);
    for number in UNKNOWN_IDS {
        assert_error(
            store.match_info(MatchId::new(number)),
            &format!("match {number}"),
        );
        assert_error(
            store.match_games(MatchId::new(number)),
            &format!("the games of match {number}"),
        );
    }
}

// 14. A game id that does not exist is an error, also when a match has that number.
#[test]
fn reading_an_unknown_game_is_an_error() {
    let folder = TestFolder::new("unknown_game");
    let mut store = open(&folder.db());
    let id = add_match(&mut store, &heu("a", "b"));
    add_match(&mut store, &heu("c", "d"));
    assert_error(store.game(GameId::new(1)), "game 1 before any game");
    add_game(&mut store, id, 1);
    assert_error(store.game(GameId::new(2)), "game 2 of one game");
    for number in UNKNOWN_IDS {
        assert_error(store.game(GameId::new(number)), &format!("game {number}"));
    }
}

// 15. A game for a match that does not exist is refused and not kept, and the next game gets the
//     number it would have had.
#[test]
fn a_game_for_an_unknown_match_is_refused_and_not_kept() {
    let folder = TestFolder::new("refused_game");
    let mut store = open(&folder.db());
    assert_error(
        store.save_game(MatchId::new(1), &numbered(1)),
        "a game before any match",
    );
    let id = add_match(&mut store, &heu("a", "b"));
    for number in UNKNOWN_IDS {
        assert_error(
            store.save_game(MatchId::new(number), &numbered(2)),
            &format!("a game for match {number}"),
        );
    }
    assert_games(&store.games().unwrap(), &[]);
    assert_games(&store.match_games(id).unwrap(), &[]);
    assert_eq!(add_game(&mut store, id, 3), GameId::new(1));
    drop(store);
    assert_games(&open(&folder.db()).games().unwrap(), &[3]);
}

// ---------- opening the file again ----------

// 16. Matches and games are still there after the file is opened again, and both numberings go
//     on. A match from before can still get games.
#[test]
fn everything_is_there_after_the_file_is_opened_again() {
    let folder = TestFolder::new("again");
    let (info_1, info_2) = (heu("a", "b"), heu("c", "d"));
    let mut store = open(&folder.db());
    let first = add_match(&mut store, &info_1);
    let second = add_match(&mut store, &info_2);
    add_game(&mut store, second, 1);
    add_game(&mut store, first, 2);
    drop(store);

    let mut store = open(&folder.db());
    assert_eq!(store.match_info(first), Ok(info_1));
    assert_eq!(store.match_info(second), Ok(info_2));
    assert_games(&store.match_games(first).unwrap(), &[2]);
    assert_games(&store.match_games(second).unwrap(), &[1]);
    assert_eq!(add_match(&mut store, &heu("e", "f")), MatchId::new(3));
    assert_eq!(add_game(&mut store, first, 3), GameId::new(3));
    drop(store);

    let store = open(&folder.db());
    assert_games(&store.match_games(first).unwrap(), &[2, 3]);
    assert_games(&store.match_games(MatchId::new(3)).unwrap(), &[]);
    assert_games(&store.games().unwrap(), &[1, 2, 3]);
}

// ---------- the database itself ----------

// 17. The table `matches` has exactly the decided columns, and `games` has a `match_id`.
#[test]
fn the_tables_have_the_decided_columns() {
    let folder = TestFolder::new("columns");
    drop(open(&folder.db()));
    assert_eq!(
        columns(&folder.db(), "matches"),
        ["engine_a", "engine_b", "games", "id", "match_type", "seed"]
    );
    assert!(columns(&folder.db(), "games").contains(&"match_id".to_string()));
}

// 18. The saved rows hold the facts of the match, and the game points to its match. A match
//     without a seed has an empty (NULL) seed.
#[test]
fn the_rows_hold_the_match_and_the_game_points_to_it() {
    let folder = TestFolder::new("rows");
    let mut store = open(&folder.db());
    add_match(
        &mut store,
        &MatchInfo::new("1v1", "random", "random", 1, None),
    );
    let id = add_match(
        &mut store,
        &MatchInfo::new("heu", "ab", "random", 6, Some(7)),
    );
    add_game(&mut store, id, 1);
    drop(store);

    let file = folder.db();
    let text = |text: &str| Value::Text(text.to_string());
    for (column, expected) in [
        ("match_type", text("heu")),
        ("engine_a", text("ab")),
        ("engine_b", text("random")),
        ("games", Value::Integer(6)),
    ] {
        let query = format!("SELECT {column} FROM matches WHERE id = 2");
        assert_eq!(value(&file, &query), expected, "{column}");
    }
    let seed = |id: i64| value(&file, &format!("SELECT seed FROM matches WHERE id = {id}"));
    assert_eq!(seed(1), Value::Null);
    assert_ne!(seed(2), Value::Null);
    assert_eq!(
        value(&file, "SELECT match_id FROM games WHERE id = 1"),
        Value::Integer(2)
    );
}

// 19. The format number of a new database is 2, and it stays 2 after saving and opening again.
#[test]
fn the_format_number_is_2() {
    let folder = TestFolder::new("format");
    let format = || value(&folder.db(), "PRAGMA user_version");
    drop(open(&folder.db()));
    assert_eq!(format(), Value::Integer(2), "a new database");
    let mut store = open(&folder.db());
    let id = add_match(&mut store, &heu("a", "b"));
    add_game(&mut store, id, 1);
    drop(store);
    assert_eq!(format(), Value::Integer(2), "after saving");
}

// 20. A database with format 1 (games without matches) is refused, and the file is left exactly
//     as it was.
#[test]
fn a_database_with_format_1_is_refused_and_left_as_it_was() {
    let folder = TestFolder::new("format_1");
    let file = folder.db();
    Connection::open(&file)
        .expect("the database must open")
        .execute_batch(FORMAT_1)
        .expect("the old database must be written");
    let before = fs::read(&file).expect("the file must be readable");

    assert_error(SqliteStore::open(&file), "a database with format 1");

    assert!(
        fs::read(&file).expect("the file must be readable") == before,
        "the refused file must not change"
    );
    assert_eq!(value(&file, "PRAGMA user_version"), Value::Integer(1));
    assert_eq!(
        value(&file, "SELECT count(*) FROM games"),
        Value::Integer(1)
    );
}
