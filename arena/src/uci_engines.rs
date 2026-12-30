//! The engines of the config file: every one is a UCI program.

use engine_api::SearchLimits;

use crate::config::ArenaConfig;
use crate::engines::{EngineRegistry, RegistryError};
use crate::game::Player;
use crate::uci_player::UciPlayer;

/// The registry of the engines named in the config file.
pub struct UciEngines<'a> {
    /// The settings that name the engines.
    config: &'a ArenaConfig,
    /// The limits per move of the match type, for what an engine does not set itself.
    limits: SearchLimits,
}

impl<'a> UciEngines<'a> {
    /// The engines of `config`, in a match whose type has `limits` per move.
    pub fn new(config: &'a ArenaConfig, limits: SearchLimits) -> UciEngines<'a> {
        UciEngines { config, limits }
    }

    /// The limits per move the engine called `name` plays with: each limit is the engine's own
    /// when it sets one, and the match type's otherwise. `None` when there is no such engine.
    pub fn limits_of(&self, name: &str) -> Option<SearchLimits> {
        let own = self.config.engine(name)?.limits();
        Some(SearchLimits {
            depth: own.depth.or(self.limits.depth),
            nodes: own.nodes.or(self.limits.nodes),
            time: own.time.or(self.limits.time),
        })
    }
}

impl EngineRegistry for UciEngines<'_> {
    /// The names of all engines in the config file.
    fn names(&self) -> Vec<String> {
        let names = self.config.engine_names();
        names.into_iter().map(String::from).collect()
    }

    /// Starts the program of the engine called `name`.
    fn make(&self, name: &str) -> Result<Box<dyn Player + Send>, RegistryError> {
        let (Some(engine), Some(limits)) = (self.config.engine(name), self.limits_of(name)) else {
            return Err(RegistryError::new(name, "is not in the config file"));
        };
        Ok(Box::new(UciPlayer::start(name, engine, limits)?))
    }
}
