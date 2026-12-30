//! One match type of the config file: `[match_types.NAME]`.

use std::time::Duration;

use engine_api::SearchLimits;
use serde::Deserialize;

use super::error::{ConfigError, wrong};
use super::limits::checked_limits;

/// One match type: a named kind of match (a quick check, a rating run, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct MatchTypeConfig {
    /// How many games the match has.
    games: usize,
    /// Where its games start.
    openings: OpeningSource,
    /// The time each side has for the whole game.
    time: Duration,
    /// The time each side gets back after every move.
    increment: Duration,
    /// The seed its openings are drawn with, when the file fixes one.
    seed: Option<u64>,
    /// The limits per move; one that is not in the file is `None`.
    limits: SearchLimits,
}

impl MatchTypeConfig {
    /// How many games the match has.
    pub fn games(&self) -> usize {
        self.games
    }

    /// Where its games start.
    pub fn openings(&self) -> OpeningSource {
        self.openings
    }

    /// The time each side has for the whole game.
    pub fn time(&self) -> Duration {
        self.time
    }

    /// The time each side gets back after every move.
    pub fn increment(&self) -> Duration {
        self.increment
    }

    /// The seed its openings are drawn with, or `None` when every run draws new ones.
    pub fn seed(&self) -> Option<u64> {
        self.seed
    }

    /// The limits per move this match type sets (`depth`, `nodes`, `move_seconds` in the file). A limit
    /// that is not in the file is `None`.
    pub fn limits(&self) -> SearchLimits {
        self.limits
    }
}

/// Where the games of a match type start. In the file it is the name in lowercase (`"book"`,
/// `"start"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpeningSource {
    /// Openings drawn at random from the opening file, each played with both colors.
    Book,
    /// Every game from the normal start position.
    Start,
}

/// One `[match_types.NAME]` table as serde reads it. A key that may be left out is an `Option`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawMatchType {
    games: i64,
    openings: OpeningSource,
    time_seconds: f64,
    increment_seconds: Option<f64>,
    seed: Option<i64>,
    depth: Option<i64>,
    nodes: Option<i64>,
    move_seconds: Option<f64>,
}

impl RawMatchType {
    /// The match type, once its rules hold: at least one game, an even number of them with the
    /// book, a time and limits above zero. `at` is its name in the file (`match_types.heu`).
    pub(super) fn checked(self, at: &str) -> Result<MatchTypeConfig, ConfigError> {
        let games = match usize::try_from(self.games) {
            Ok(games) if games >= 1 => games,
            _ => return Err(wrong(at, "games", "must be 1 or more")),
        };
        if self.openings == OpeningSource::Book && games % 2 != 0 {
            // every opening of the book is played with both colors
            return Err(wrong(
                at,
                "games",
                "must be even when `openings` is \"book\"",
            ));
        }
        let time = seconds(self.time_seconds, at, "time_seconds")?;
        if time.is_zero() {
            return Err(wrong(at, "time_seconds", "must be above 0"));
        }
        let increment = match self.increment_seconds {
            Some(number) => seconds(number, at, "increment_seconds")?,
            None => Duration::ZERO,
        };
        let seed = match self.seed {
            Some(seed) => {
                Some(u64::try_from(seed).map_err(|_| wrong(at, "seed", "must be 0 or more"))?)
            }
            None => None,
        };
        Ok(MatchTypeConfig {
            games,
            openings: self.openings,
            time,
            increment,
            seed,
            limits: checked_limits(self.depth, self.nodes, self.move_seconds, at)?,
        })
    }
}

/// `number` seconds as a duration. An error for a number below zero, and for what no duration
/// can hold (infinity, not-a-number).
pub(super) fn seconds(number: f64, at: &str, key: &str) -> Result<Duration, ConfigError> {
    Duration::try_from_secs_f64(number)
        .map_err(|_| wrong(at, key, "must be a number of seconds, 0 or more"))
}
