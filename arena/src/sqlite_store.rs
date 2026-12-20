//! Games kept in a SQLite database file: the [`Store`] that the arena program uses.
//!
//! The database has one table, `games`, with one row per game ([`row`] holds its columns and
//! how a game is written in them). SQLite is built into the program (crate `rusqlite`), so the
//! database is just a file: nothing to install and nothing to start.

mod row;

use std::fs;
use std::path::Path;

use rusqlite::Connection;

use crate::store::{GameRecord, Store, StoreError};
use row::GameRow;

/// The number of the saved format, kept in the database itself (SQLite's `user_version`). It
/// goes up when the table changes, so a file in another format is refused instead of misread.
const FORMAT: i64 = 1;

/// Keeps games in a SQLite database file.
pub struct SqliteStore {
    /// The open database.
    db: Connection,
}

impl SqliteStore {
    /// Opens the database file at `path`. The file, its table and the folders of `path` are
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
        // a new database has format 0: it gets the table and the format number
        let format: i64 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| failed(&at, &error))?;
        match format {
            0 => {
                GameRow::create_table(&db).map_err(|error| failed(&at, &error))?;
                db.pragma_update(None, "user_version", FORMAT)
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
}

impl Store for SqliteStore {
    /// Adds `game` as one new row.
    fn save_game(&mut self, game: &GameRecord) -> Result<(), StoreError> {
        GameRow::of(game)
            .insert(&self.db)
            .map_err(|error| StoreError::new(&error.to_string()))
    }

    /// All kept games, in the order they were saved. A row that cannot be a game is an error
    /// that names the row (`game 3: ...`).
    fn games(&self) -> Result<Vec<GameRecord>, StoreError> {
        let rows = GameRow::all(&self.db).map_err(|error| StoreError::new(&error.to_string()))?;
        let mut games = Vec::with_capacity(rows.len());
        for (id, row) in rows {
            let game = row
                .record()
                .map_err(|problem| StoreError::new(&format!("game {id}: {problem}")))?;
            games.push(game);
        }
        Ok(games)
    }
}

/// The error for a database file at `at` that SQLite could not open or read.
fn failed(at: &dyn std::fmt::Display, error: &rusqlite::Error) -> StoreError {
    StoreError::new(&format!("{at}: {error}"))
}
