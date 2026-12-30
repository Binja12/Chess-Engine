//! One row of the `matches` table.
//!
//! | Column | Content |
//! |---|---|
//! | `id` | 1, 2, 3 ... in the order the matches were started |
//! | `match_type` | the name of the match type: `heu` |
//! | `engine_a`, `engine_b` | the names of the engines |
//! | `games` | how many games were planned |
//! | `seed` | the seed of the openings, as text since SQLite's numbers are too small for the biggest ones; empty (NULL) when none were drawn |

use rusqlite::{Connection, OptionalExtension, params};

use crate::store::MatchInfo;

/// The SQL that creates the table.
pub(super) const CREATE_TABLE: &str = "CREATE TABLE matches (
    id         INTEGER PRIMARY KEY,
    match_type TEXT NOT NULL,
    engine_a   TEXT NOT NULL,
    engine_b   TEXT NOT NULL,
    games      INTEGER NOT NULL,
    seed       TEXT
);";

/// Adds the match `info` to the table in `db` and gives its id.
pub(super) fn insert(db: &Connection, info: &MatchInfo) -> rusqlite::Result<i64> {
    let games = i64::try_from(info.games())
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    db.execute(
        "INSERT INTO matches (match_type, engine_a, engine_b, games, seed)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            info.match_type(),
            info.engine_a(),
            info.engine_b(),
            games,
            info.seed().map(|seed| seed.to_string())
        ],
    )?;
    Ok(db.last_insert_rowid())
}

/// The match `id` of the table in `db`, or `None` when there is no such row. The inner error
/// says what is wrong with a row that cannot be a match.
pub(super) fn find(
    db: &Connection,
    id: i64,
) -> rusqlite::Result<Option<Result<MatchInfo, String>>> {
    db.query_row(
        "SELECT match_type, engine_a, engine_b, games, seed FROM matches WHERE id = ?1",
        [id],
        |row| {
            let names: [String; 3] = [row.get(0)?, row.get(1)?, row.get(2)?];
            Ok(match_info(names, row.get(3)?, row.get(4)?))
        },
    )
    .optional()
}

/// The match with these columns: the type and the two engines, the number of games, the seed.
fn match_info(names: [String; 3], games: i64, seed: Option<String>) -> Result<MatchInfo, String> {
    let games = usize::try_from(games).map_err(|_| format!("`{games}` games cannot be"))?;
    let seed = match seed {
        Some(text) => Some(
            text.parse()
                .map_err(|_| format!("seed `{text}` is not a number"))?,
        ),
        None => None,
    };
    let [match_type, engine_a, engine_b] = names;
    Ok(MatchInfo::new(
        &match_type,
        &engine_a,
        &engine_b,
        games,
        seed,
    ))
}
