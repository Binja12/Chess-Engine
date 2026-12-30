//! One engine of the config file: `[engines.NAME]`.
//!
//! Every engine in the config is a UCI program, our own engines too (`uci.exe ab`): a match then
//! compares two programs under the same conditions.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use engine_api::SearchLimits;
use serde::Deserialize;

use super::error::{ConfigError, filled};
use super::limits::checked_limits;

/// How one engine is run: the UCI program to start, the arguments it is started with, and the
/// options it is given after it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineConfig {
    /// The program to start.
    program: PathBuf,
    /// The arguments the program is started with.
    args: Vec<String>,
    /// The UCI options set after the program starts, in alphabetical order of their names.
    options: Vec<(String, OptionSetting)>,
    /// The limits per move; one that is not in the file is `None`.
    limits: SearchLimits,
}

impl EngineConfig {
    /// The program to start.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// The arguments the program is started with.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// The UCI options set after the program starts, each with its name, in alphabetical order
    /// of the names.
    pub fn options(&self) -> &[(String, OptionSetting)] {
        &self.options
    }

    /// The limits per move this engine sets (`depth`, `nodes`, `move_seconds` in the file). A limit
    /// that is not in the file is `None`.
    pub fn limits(&self) -> SearchLimits {
        self.limits
    }
}

/// The value a UCI option is set to. In the file it is written plainly (`true`, `1320`,
/// `"tables"`), and serde picks the kind that fits (`untagged`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum OptionSetting {
    /// On or off (`true` / `false` in the file).
    Check(bool),
    /// A whole number.
    Spin(i64),
    /// Text.
    Text(String),
}

/// One `[engines.NAME]` table as serde reads it. A key that may be left out is an `Option`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawEngine {
    program: String,
    args: Option<Vec<String>>,
    options: Option<BTreeMap<String, OptionSetting>>,
    depth: Option<i64>,
    nodes: Option<i64>,
    move_seconds: Option<f64>,
}

impl RawEngine {
    /// The engine, once its rules hold: the program is named, and
    /// every limit is above zero. `at` is the engine's name in the
    /// file (`engines.ab`).
    pub(super) fn checked(self, at: &str) -> Result<EngineConfig, ConfigError> {
        Ok(EngineConfig {
            program: PathBuf::from(filled(self.program, at, "program")?),
            args: self.args.unwrap_or_default(),
            // a BTreeMap gives its entries in alphabetical order of the names
            options: self.options.unwrap_or_default().into_iter().collect(),
            limits: checked_limits(self.depth, self.nodes, self.move_seconds, at)?,
        })
    }
}
