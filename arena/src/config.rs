//! The arena's settings, read from its config file (TOML).
//!
//! Everything that is a setting and not logic lives in the file, so that changing one is an edit
//! of the file and not of the code: how many games run at once, where games are kept, the rating
//! function, the opening file, the engines by name, and the match types.
//!
//! Reading has two steps. First serde fills raw structs that have the shape of the file: it finds
//! every key, checks its type, and refuses a missing or an unknown key. Then the rules serde
//! cannot know are checked by hand (`checked`), which turns a raw struct into the real one.
//!
//! - this file: the whole config ([`ArenaConfig`]) and its two fixed tables;
//! - `engine`: one engine ([`EngineConfig`]);
//! - `match_type`: one match type ([`MatchTypeConfig`]);
//! - `limits`: the limits per move, which both can set;
//! - `error`: the error ([`ConfigError`]) and the helpers that make one.

mod engine;
mod error;
mod limits;
mod match_type;

pub use engine::{EngineConfig, OptionSetting};
pub use error::ConfigError;
pub use match_type::{MatchTypeConfig, OpeningSource};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml::Value;

use engine::RawEngine;
use error::{filled, inside, wrong};
use match_type::RawMatchType;

/// The settings of the arena.
#[derive(Clone, Debug, PartialEq)]
pub struct ArenaConfig {
    /// How many games are played at the same time.
    parallel_games: usize,
    /// Where played games are kept: a folder now, a database address later.
    storage: String,
    /// The name of the rating function to use.
    rating: String,
    /// The opening file. When it is missing, the arena downloads the book again.
    opening_file: PathBuf,
    /// The engines that can play, by name.
    engines: BTreeMap<String, EngineConfig>,
    /// The match types, by name.
    match_types: BTreeMap<String, MatchTypeConfig>,
}

impl ArenaConfig {
    /// The settings in `text`, the content of a config file. Only the text is read: whether the
    /// files it names exist is not checked here. The error names the setting that is wrong.
    pub fn from_toml(text: &str) -> Result<ArenaConfig, ConfigError> {
        // step 1: serde fills the raw structs
        let raw: RawConfig =
            toml::from_str(text).map_err(|error| ConfigError::new(error.to_string().trim()))?;

        // step 2: the rules between and about the values
        let mut engines = BTreeMap::new();
        for (name, value) in raw.engines {
            let at = format!("engines.{name}");
            let engine: RawEngine = value.try_into().map_err(|error| inside(&at, &error))?;
            engines.insert(name, engine.checked(&at)?);
        }
        let mut match_types = BTreeMap::new();
        for (name, value) in raw.match_types {
            let at = format!("match_types.{name}");
            let test: RawMatchType = value.try_into().map_err(|error| inside(&at, &error))?;
            match_types.insert(name, test.checked(&at)?);
        }
        Ok(ArenaConfig {
            parallel_games: checked_parallel_games(raw.arena.parallel_games)?,
            storage: filled(raw.arena.storage, "arena", "storage")?,
            rating: filled(raw.arena.rating, "arena", "rating")?,
            opening_file: PathBuf::from(filled(raw.openings.file, "openings", "file")?),
            engines,
            match_types,
        })
    }

    /// How many games are played at the same time.
    pub fn parallel_games(&self) -> usize {
        self.parallel_games
    }

    /// Where played games are kept.
    pub fn storage(&self) -> &str {
        &self.storage
    }

    /// The name of the rating function to use.
    pub fn rating(&self) -> &str {
        &self.rating
    }

    /// The opening file.
    pub fn opening_file(&self) -> &Path {
        &self.opening_file
    }

    /// The names of all engines, in alphabetical order.
    pub fn engine_names(&self) -> Vec<&str> {
        self.engines.keys().map(String::as_str).collect()
    }

    /// The settings of the engine called `name`, or `None` when there is no such engine.
    pub fn engine(&self, name: &str) -> Option<&EngineConfig> {
        self.engines.get(name)
    }

    /// The names of all match types, in alphabetical order.
    pub fn match_type_names(&self) -> Vec<&str> {
        self.match_types.keys().map(String::as_str).collect()
    }

    /// The settings of the match type called `name`, or `None` when there is no such match type.
    pub fn match_type(&self, name: &str) -> Option<&MatchTypeConfig> {
        self.match_types.get(name)
    }
}

/// The config file as serde reads it: the same shape as the file, every value still unchecked.
/// The engines and match types stay raw values here and are read one by one, so that an error in
/// one of them can name it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    arena: RawArena,
    openings: RawOpenings,
    #[serde(default)]
    engines: BTreeMap<String, Value>,
    #[serde(default)]
    match_types: BTreeMap<String, Value>,
}

/// The `[arena]` table as serde reads it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawArena {
    parallel_games: i64,
    storage: String,
    rating: String,
}

/// The `[openings]` table as serde reads it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOpenings {
    file: String,
}

/// `arena.parallel_games`, once it is from 1 to the number of logical processors of this
/// machine.
fn checked_parallel_games(games: i64) -> Result<usize, ConfigError> {
    let processors = std::thread::available_parallelism().map_or(1, |count| count.get());
    match usize::try_from(games) {
        Ok(games) if (1..=processors).contains(&games) => Ok(games),
        _ => Err(wrong(
            "arena",
            "parallel_games",
            &format!("must be from 1 to {processors}, the logical processors of this machine"),
        )),
    }
}
