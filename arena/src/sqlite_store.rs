//! Games kept in a SQLite database file: the [`Store`] that the arena program uses.
//!
//! The database has one table, `games`, with one row per game ([`row`] holds its columns and
//! how a game is written in them). SQLite is built into the program (crate `rusqlite`), so the
//! database is just a file: nothing to install and nothing to start.

mod match_row;
mod row;

use std::fs;
use std::path::Path;

use rusqlite::Connection;

use crate::store::{GameId, GameRecord, MatchId, MatchInfo, Store, StoreError};
use row::{GameRow, Which};

/// The number of the saved format, kept in the database itself (SQLite's `user_version`). It
/// goes up when a table changes, so a file in another format is refused instead of misread.
const FORMAT: i64 = 2;

/// Keeps matches and their games in a SQLite database file.
pub struct SqliteStore {
    /// The open database.
    db: Connection,
}

impl SqliteStore {
    /// Opens the database file at `path`. The file, its tables and the folders of `path` are
    /// created when they are missing. A file that is not a database, or a database in another
    /// format, is an error.
    pub fn open(path: &Path) -> Result<SqliteStore, StoreError> {
        let at = path.display();
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| {
                StoreError::new(&format!("cannot create the folder of {at}: {error}"))
            })?;
        }
        let db = Connection::open(path).map_err(|error| failed(&at, &error))?;
        // a new database has format 0: it gets the tables and the format number,
        // all or nothing
        let format: i64 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| failed(&at, &error))?;
        match format {
            0 => {
                db.execute_batch(&format!(
                    "BEGIN; {} {} PRAGMA user_version = {FORMAT}; COMMIT;",
                    match_row::CREATE_TABLE,
                    row::CREATE_TABLE
                ))
                .map_err(|error| failed(&at, &error))?;
            }
            FORMAT => {}
            other => {
                return Err(StoreError::new(&format!(
                    "{at} has format {other}, this program reads format {FORMAT}"
                )));
            }
        }
        Ok(SqliteStore { db })
    }

    /// The games that `which` asks for, each with its id, in the order they were saved. A row
    /// that cannot be a game is an error that names the row (`game 3: ...`).
    fn read(&self, which: Which) -> Result<Vec<GameRecord>, StoreError> {
        let mut games = Vec::new();
        for (id, row) in GameRow::read(&self.db, which).map_err(in_database)? {
            let game = row
                .record()
                .map_err(|problem| StoreError::new(&format!("game {id}: {problem}")))?;
            games.push(game);
        }
        Ok(games)
    }
}

impl Store for SqliteStore {
    /// Adds the match as one new row of `matches`.
    fn new_match(&mut self, info: &MatchInfo) -> Result<MatchId, StoreError> {
        let id = match_row::insert(&self.db, info).map_err(in_database)?;
        Ok(MatchId::new(id))
    }

    /// Adds `game` as one new row of `games`.
    fn save_game(&mut self, id: MatchId, game: &GameRecord) -> Result<GameId, StoreError> {
        self.match_info(id)?;
        let game = GameRow::of(game)
            .insert(&self.db, id.number())
            .map_err(in_database)?;
        Ok(GameId::new(game))
    }

    /// The match `id`. A row that cannot be a match is an error too (`match 3: ...`).
    fn match_info(&self, id: MatchId) -> Result<MatchInfo, StoreError> {
        match match_row::find(&self.db, id.number()).map_err(in_database)? {
            Some(info) => {
                info.map_err(|problem| StoreError::new(&format!("match {id}: {problem}")))
            }
            None => Err(StoreError::new(&format!("there is no match {id}"))),
        }
    }

    /// The games of the match `id`, in the order they were saved.
    fn match_games(&self, id: MatchId) -> Result<Vec<GameRecord>, StoreError> {
        self.match_info(id)?;
        self.read(Which::Match(id.number()))
    }

    /// The game `id`.
    fn game(&self, id: GameId) -> Result<GameRecord, StoreError> {
        let found = self.read(Which::Game(id.number()))?.pop();
        found.ok_or_else(|| StoreError::new(&format!("there is no game {id}")))
    }

    /// All kept games, in the order they were saved.
    fn games(&self) -> Result<Vec<GameRecord>, StoreError> {
        self.read(Which::All)
    }
}

/// The error for a query that SQLite could not run.
fn in_database(error: rusqlite::Error) -> StoreError {
    StoreError::new(&error.to_string())
}

/// The error for a database file at `at` that SQLite could not open or read.
fn failed(at: &dyn std::fmt::Display, error: &rusqlite::Error) -> StoreError {
    StoreError::new(&format!("{at}: {error}"))
}
