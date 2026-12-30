//! The contract for getting a player by its engine's name.

use std::fmt;

use crate::game::Player;

/// Knows the engines that can play, each under a name (`ab`, `random`, `stockfish1320`), and
/// makes them. Whoever asks does not know whether the engine is Rust code in this program or
/// another program behind it.
pub trait EngineRegistry {
    /// The names of all engines this registry can make.
    fn names(&self) -> Vec<String>;

    /// A new player with the engine called `name`. Every call makes a new one, so two games
    /// never share an engine. It can be moved to the thread its game runs on (`Send`).
    fn make(&self, name: &str) -> Result<Box<dyn Player + Send>, RegistryError>;
}

/// Why an engine could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryError {
    /// The name that was asked for.
    name: String,
    /// What went wrong.
    problem: String,
}

impl RegistryError {
    /// The error of making the engine called `name`, with what went wrong.
    pub fn new(name: &str, problem: &str) -> RegistryError {
        RegistryError {
            name: name.to_string(),
            problem: problem.to_string(),
        }
    }

    /// The name that was asked for.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for RegistryError {
    /// Writes the error as `engine stockfish1320: ...`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "engine {}: {}", self.name, self.problem)
    }
}
