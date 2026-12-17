//! The error of a config file, and the helpers that make one.

use std::fmt;

/// Why a config file could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    /// What is wrong, naming the setting.
    problem: String,
}

impl ConfigError {
    /// The error with what is wrong.
    pub fn new(problem: &str) -> ConfigError {
        ConfigError {
            problem: problem.to_string(),
        }
    }
}

impl fmt::Display for ConfigError {
    /// Writes the error as `config: ...`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "config: {}", self.problem)
    }
}

/// The error that the setting `key` inside `at` is wrong, with what is wrong with it
/// (`arena` + `storage` is named `arena.storage`).
pub(super) fn wrong(at: &str, key: &str, problem: &str) -> ConfigError {
    ConfigError::new(&format!("`{at}.{key}` {problem}"))
}

/// The error serde gave while reading the engine or match type called `at`, with that name in
/// front of it.
pub(super) fn inside(at: &str, error: &toml::de::Error) -> ConfigError {
    ConfigError::new(&format!("`{at}`: {}", error.to_string().trim()))
}

/// `text`, the value of the setting `key` inside `at`, which must not be empty.
pub(super) fn filled(text: String, at: &str, key: &str) -> Result<String, ConfigError> {
    if text.is_empty() {
        return Err(wrong(at, key, "must not be empty"));
    }
    Ok(text)
}
