//! One row of the `games` table, and how a game is written in its columns.
//!
//! Every column is a number or a text a person can read in a database viewer:
//!
//! | Column | Content |
//! |---|---|
//! | `id` | 1, 2, 3 ... in the order of saving |
//! | `match_id` | the `id` of its match in the `matches` table |
//! | `white`, `black` | the names |
//! | `time_control` | `120+1 120+1 0`: White's time and increment, Black's, the margin, in seconds; empty (NULL) in a game without clocks |
//! | `start` | the opening's start position, as FEN |
//! | `opening` | the opening's moves: `e2e4 e7e5` |
//! | `moves` | the played moves, one entry each: `e2e4 3.12 117.88, e7e5 2 118.5` (the move, the seconds it took, the seconds left; no third part without clocks) |
//! | `result` | `1-0`, `0-1`, `1/2-1/2` |
//! | `reason` | `checkmate`, `stalemate`, `fifty moves`, ... |

use std::time::Duration;

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::Position;
use rusqlite::{Connection, params};

use crate::game::{SideTime, TimeControl};
use crate::openings::Opening;
use crate::store::{GameRecord, GameResult, PlayedMove, Reason};

/// The texts of the results, as they are written in PGN.
const RESULTS: [(GameResult, &str); 3] = [
    (GameResult::WhiteWins, "1-0"),
    (GameResult::BlackWins, "0-1"),
    (GameResult::Draw, "1/2-1/2"),
];

/// The texts of the reasons.
const REASONS: [(Reason, &str); 8] = [
    (Reason::Checkmate, "checkmate"),
    (Reason::Stalemate, "stalemate"),
    (Reason::FiftyMoves, "fifty moves"),
    (Reason::Repetition, "repetition"),
    (Reason::InsufficientMaterial, "insufficient material"),
    (Reason::IllegalMove, "illegal move"),
    (Reason::NoMove, "no move"),
    (Reason::Timeout, "timeout"),
];

/// The SQL that creates the table.
pub(super) const CREATE_TABLE: &str = "CREATE TABLE games (
    id           INTEGER PRIMARY KEY,
    match_id     INTEGER NOT NULL REFERENCES matches (id),
    white        TEXT NOT NULL,
    black        TEXT NOT NULL,
    time_control TEXT,
    start        TEXT NOT NULL,
    opening      TEXT NOT NULL,
    moves        TEXT NOT NULL,
    result       TEXT NOT NULL,
    reason       TEXT NOT NULL
);";

/// Which rows of the table to read.
pub(super) enum Which {
    /// The one with this `id`.
    Game(i64),
    /// Those of the match with this `id`.
    Match(i64),
    /// Every row.
    All,
}

/// One game as it stands in the table: every column but the two ids, as text.
pub(super) struct GameRow {
    white: String,
    black: String,
    time_control: Option<String>,
    start: String,
    opening: String,
    moves: String,
    result: String,
    reason: String,
}

impl GameRow {
    /// The row that holds `game`.
    pub(super) fn of(game: &GameRecord) -> GameRow {
        let opening: Vec<String> = game.opening().moves().iter().map(Move::to_string).collect();
        let moves: Vec<String> = game.moves().iter().map(entry).collect();
        GameRow {
            white: game.white().to_string(),
            black: game.black().to_string(),
            time_control: game.time_control().map(time_control_text),
            start: game.opening().start().to_fen(),
            opening: opening.join(" "),
            moves: moves.join(", "),
            result: text_of(&RESULTS, game.result()).to_string(),
            reason: text_of(&REASONS, game.reason()).to_string(),
        }
    }

    /// Adds the row to the table in `db` as a game of the match `match_id`, and gives its `id`.
    pub(super) fn insert(&self, db: &Connection, match_id: i64) -> rusqlite::Result<i64> {
        db.execute(
            "INSERT INTO games (match_id, white, black, time_control, start, opening, moves, result, reason)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                match_id,
                self.white,
                self.black,
                self.time_control,
                self.start,
                self.opening,
                self.moves,
                self.result,
                self.reason
            ],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// The rows of the table in `db` that `which` asks for, each with its `id`, in the order the rows were added.
    pub(super) fn read(db: &Connection, which: Which) -> rusqlite::Result<Vec<(i64, GameRow)>> {
        let (condition, id) = match which {
            Which::Game(id) => ("id = ?1", id),
            Which::Match(id) => ("match_id = ?1", id),
            // true for every row
            Which::All => ("?1 = 0", 0),
        };
        let mut query = db.prepare(&format!(
            "SELECT id, white, black, time_control, start, opening, moves, result, reason
             FROM games WHERE {condition} ORDER BY id"
        ))?;
        let rows = query.query_map([id], |row| {
            let game = GameRow {
                white: row.get(1)?,
                black: row.get(2)?,
                time_control: row.get(3)?,
                start: row.get(4)?,
                opening: row.get(5)?,
                moves: row.get(6)?,
                result: row.get(7)?,
                reason: row.get(8)?,
            };
            Ok((row.get(0)?, game))
        })?;
        rows.collect()
    }

    /// The game the row holds. An error, with what is wrong, when a column's text is not what
    /// [`GameRow::of`] writes, or names a move that is not legal where it is played.
    pub(super) fn record(&self) -> Result<GameRecord, String> {
        let start = Position::from_fen(&self.start)
            .map_err(|error| format!("start `{}` is not a position: {error}", self.start))?;
        // the moves are found by playing the game again from its start
        let mut pos = start.clone();
        let mut opening = Vec::new();
        for text in self.opening.split_whitespace() {
            opening
                .push(play(&mut pos, text).ok_or(format!("opening move `{text}` is not legal"))?);
        }
        let mut moves = Vec::new();
        if !self.moves.is_empty() {
            for text in self.moves.split(", ") {
                moves.push(played_move(&mut pos, text)?);
            }
        }
        let time_control = match &self.time_control {
            Some(text) => {
                Some(time_control(text).ok_or(format!("time control `{text}` is not understood"))?)
            }
            None => None,
        };
        let result = value_of(&RESULTS, &self.result)
            .ok_or(format!("result `{}` is not known", self.result))?;
        let reason = value_of(&REASONS, &self.reason)
            .ok_or(format!("reason `{}` is not known", self.reason))?;
        Ok(GameRecord::new(
            &self.white,
            &self.black,
            Opening::new(start, opening),
            time_control,
            moves,
            result,
            reason,
        ))
    }
}

/// The text of `value` in `table`.
fn text_of<T: PartialEq + Copy>(table: &[(T, &'static str)], value: T) -> &'static str {
    let found = table.iter().find(|(known, _)| *known == value);
    found.map_or("", |(_, text)| text)
}

/// The value that `table` writes as `text`, or `None` when there is none.
fn value_of<T: Copy>(table: &[(T, &'static str)], text: &str) -> Option<T> {
    let found = table.iter().find(|(_, known)| *known == text);
    found.map(|(value, _)| *value)
}

/// One played move as its entry in the `moves` column: `e2e4 3.12 117.88`, or `e2e4 3.12` when
/// it has no clock.
fn entry(played: &PlayedMove) -> String {
    let (mv, used) = (played.mv(), seconds(played.used()));
    match played.left() {
        Some(left) => format!("{mv} {used} {}", seconds(left)),
        None => format!("{mv} {used}"),
    }
}

/// The played move that the entry `text` holds, played on `pos`. An error when the entry does
/// not have two or three parts, a time is not understood, or the move is not legal in `pos`.
fn played_move(pos: &mut Position, text: &str) -> Result<PlayedMove, String> {
    let parts: Vec<&str> = text.split(' ').collect();
    let (mv, used, left) = match parts[..] {
        [mv, used] => (mv, used, None),
        [mv, used, left] => (mv, used, Some(left)),
        _ => return Err(format!("move entry `{text}` does not have 2 or 3 parts")),
    };
    let time = |text: &str| duration(text).ok_or(format!("time `{text}` is not understood"));
    let mv = play(pos, mv).ok_or(format!("move `{mv}` is not legal"))?;
    Ok(PlayedMove::new(
        mv,
        time(used)?,
        left.map(time).transpose()?,
    ))
}

/// Plays the legal move of `pos` that is written `text` (`e2e4`, `e7e8q`) and gives it. `None`,
/// and `pos` unchanged, when no legal move is written that way.
fn play(pos: &mut Position, text: &str) -> Option<Move> {
    let legal = legal_moves(pos);
    let mv = legal.as_slice().iter().find(|mv| mv.to_string() == text)?;
    pos.make_move(*mv);
    Some(*mv)
}

/// A time control as text: `120+1 120+1 0` (White, Black, the margin).
fn time_control_text(control: TimeControl) -> String {
    let side = |side: SideTime| format!("{}+{}", seconds(side.time()), seconds(side.increment()));
    format!(
        "{} {} {}",
        side(control.white()),
        side(control.black()),
        seconds(control.margin())
    )
}

/// The time control that `text` holds, or `None` when it is not written as
/// [`time_control_text`] writes it.
fn time_control(text: &str) -> Option<TimeControl> {
    let side = |text: &str| {
        let (time, increment) = text.split_once('+')?;
        Some(SideTime::new(duration(time)?, duration(increment)?))
    };
    let parts: Vec<&str> = text.split(' ').collect();
    let [white, black, margin] = parts[..] else {
        return None;
    };
    Some(TimeControl::new(
        side(white)?,
        side(black)?,
        duration(margin)?,
    ))
}

/// A time as seconds in text, exact to the nanosecond: `120`, `3.12`, `0.000000001`.
fn seconds(time: Duration) -> String {
    if time.subsec_nanos() == 0 {
        return time.as_secs().to_string();
    }
    let fraction = format!("{:09}", time.subsec_nanos());
    format!("{}.{}", time.as_secs(), fraction.trim_end_matches('0'))
}

/// The time that `text` holds, or `None` when it is not written as [`seconds`] writes it:
/// digits, and after a `.` one to nine more digits.
fn duration(text: &str) -> Option<Duration> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if digits(fraction) && fraction.len() <= 9 => (whole, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    if !digits(whole) {
        return None;
    }
    // `5` after the point is 500,000,000 nanoseconds: zeros fill the nine places
    let nanos: u32 = format!("{fraction:0<9}").parse().ok()?;
    Some(Duration::new(whole.parse().ok()?, nanos))
}
