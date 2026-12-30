//! Matches: many games between two engines, several of them at the same time.
//!
//! [`play_match`] is the only place that saves games: the games run on threads of their own and
//! hand their records to it.

use std::fmt;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;

use crate::engines::EngineRegistry;
use crate::game::{GameError, Player, TimeControl, check_openings, get_ready, play_ready_game};
use crate::openings::Opening;
use crate::store::{GameRecord, GameResult, MatchId, MatchInfo, Store, StoreError};

/// Everything a match is played with.
#[derive(Clone, Debug)]
pub struct MatchSetup {
    /// What is saved about the match: its type, engines, number of games and seed.
    info: MatchInfo,
    /// The openings, each played by two games in a row.
    openings: Vec<Opening>,
    /// The clocks of every game, or `None` for games without clocks.
    time_control: Option<TimeControl>,
    /// How many games are played at the same time, at most.
    parallel_games: usize,
}

impl MatchSetup {
    /// The match of `info`, with the clocks of `time_control` and at most `parallel_games` games
    /// at the same time (0 counts as 1).
    ///
    /// Two games in a row share an opening: engine A is White in the first and Black in the
    /// second. After the last opening the list starts over, so a match from the start position
    /// has one opening for all its games.
    pub fn new(
        info: MatchInfo,
        openings: Vec<Opening>,
        time_control: Option<TimeControl>,
        parallel_games: usize,
    ) -> MatchSetup {
        MatchSetup {
            info,
            openings,
            time_control,
            parallel_games,
        }
    }

    /// What is saved about the match.
    pub fn info(&self) -> &MatchInfo {
        &self.info
    }
}

/// Why a match was not played, or not to its end.
#[derive(Debug, PartialEq, Eq)]
pub enum MatchError {
    /// The match has no openings. Nothing is saved.
    NoOpenings,
    /// An opening cannot be used, since the game is already over after its moves. Nothing is
    /// saved.
    Opening(GameError),
    /// The match or one of its games could not be saved.
    Store(StoreError),
    /// Too many launches failed, so the match was stopped. Its finished games are saved.
    Launches {
        /// The match that was stopped.
        id: MatchId,
        /// What went wrong at the last launch that failed.
        problem: String,
    },
}

impl fmt::Display for MatchError {
    /// Writes the error as one line for a person.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MatchError::NoOpenings => write!(f, "the match has no openings"),
            MatchError::Opening(error) => write!(f, "{error}"),
            MatchError::Store(error) => write!(f, "{error}"),
            MatchError::Launches { id, problem } => {
                write!(
                    f,
                    "match {id} stopped, too many games could not start: {problem}"
                )
            }
        }
    }
}

/// Plays the match of `setup` with engines made by `engines`, and saves the match and every
/// finished game in `store`, in the order the games finish. Gives the id of the saved match.
///
/// Every game gets two new engines. Making both and getting them ready for the game is one
/// launch. After a failed launch the game is tried once more; when that fails too, the game is
/// left out and the match goes on.
///
/// The match stops when three launches in a row fail, and when 10% or more of all launches
/// failed, which is looked at from the 30th launch on. Then no new game starts, the games that
/// are being played are finished and saved, and the answer is [`MatchError::Launches`]. When a
/// game cannot be saved, no new game starts either and the answer is [`MatchError::Store`].
pub fn play_match(
    setup: &MatchSetup,
    engines: &(dyn EngineRegistry + Sync),
    store: &mut dyn Store,
) -> Result<MatchId, MatchError> {
    if setup.openings.is_empty() {
        return Err(MatchError::NoOpenings);
    }
    check_openings(&setup.openings).map_err(MatchError::Opening)?;
    let id = store.new_match(&setup.info).map_err(MatchError::Store)?;

    let launches = Mutex::new(Launches::default());
    let mut unsaved = None;
    thread::scope(|scope| {
        let (finished, results) = mpsc::channel();
        let mut waiting = 0..setup.info.games();
        let mut running = 0;
        loop {
            // start games until enough are running, none are left, or the match has to stop
            while running < setup.parallel_games.max(1)
                && unsaved.is_none()
                && !lock(&launches).stopped
                && let Some(number) = waiting.next()
            {
                let (finished, launches) = (finished.clone(), &launches);
                scope.spawn(move || {
                    // a panic is handed over too, or the match would wait for this game forever
                    let game = catch_unwind(AssertUnwindSafe(|| {
                        play_one(setup, number, engines, launches)
                    }));
                    let _ = finished.send(game);
                });
                running += 1;
            }
            if running == 0 {
                break;
            }
            // cannot fail: this function keeps a sender itself
            let game = results.recv().expect("the channel is open");
            running -= 1;
            let game = game.unwrap_or_else(|panic| resume_unwind(panic));
            if let Some(game) = game
                && let Err(error) = store.save_game(id, &game)
            {
                // the first error is the one to report
                unsaved.get_or_insert(error);
            }
        }
    });

    if let Some(error) = unsaved {
        return Err(MatchError::Store(error));
    }
    let launches = launches
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    if launches.stopped {
        let problem = launches.last_problem;
        return Err(MatchError::Launches { id, problem });
    }
    Ok(id)
}

/// How many times a game is launched before it is left out.
const TRIES: usize = 2;

/// Plays game `number` of the match (counted from 0). `None` when it could not be launched, or
/// when the match was stopped before it began.
fn play_one(
    setup: &MatchSetup,
    number: usize,
    engines: &(dyn EngineRegistry + Sync),
    launches: &Mutex<Launches>,
) -> Option<GameRecord> {
    let opening = &setup.openings[number / 2 % setup.openings.len()];
    let (a, b) = (setup.info.engine_a(), setup.info.engine_b());
    let (white, black) = if number.is_multiple_of(2) {
        (a, b)
    } else {
        (b, a)
    };
    for _ in 0..TRIES {
        if lock(launches).stopped {
            return None;
        }
        let launched = launch(engines, white, black);
        let go_on = lock(launches).count(launched.as_ref().err());
        if let Ok((mut white, mut black)) = launched {
            return go_on
                .then(|| play_ready_game(&mut *white, &mut *black, opening, setup.time_control));
        }
    }
    None
}

/// Two new players, ready for a game.
type Players = (Box<dyn Player + Send>, Box<dyn Player + Send>);

/// Makes the engines called `white` and `black` and gets them ready for a game. The error is
/// the text to show.
fn launch(engines: &dyn EngineRegistry, white: &str, black: &str) -> Result<Players, String> {
    let mut white = engines.make(white).map_err(|error| error.to_string())?;
    let mut black = engines.make(black).map_err(|error| error.to_string())?;
    get_ready(&mut *white, &mut *black).map_err(|error| error.to_string())?;
    Ok((white, black))
}

/// This many failed launches in a row stop the match.
const FAILED_IN_A_ROW: usize = 3;

/// The share of failed launches is looked at from this many launches on.
const LAUNCHES_FOR_SHARE: usize = 30;

/// The launches of a match so far, and whether they stop it.
#[derive(Default)]
struct Launches {
    /// All launches.
    total: usize,
    /// Those that failed.
    failed: usize,
    /// Those that failed since the last one that worked.
    in_a_row: usize,
    /// What went wrong at the last one that failed.
    last_problem: String,
    /// True once too many failed.
    stopped: bool,
}

impl Launches {
    /// Counts one launch, with its problem when it failed. `false` when the match was already
    /// stopped before it, so its game must not begin.
    fn count(&mut self, problem: Option<&String>) -> bool {
        if self.stopped {
            return false;
        }
        self.total += 1;
        match problem {
            Some(problem) => {
                self.failed += 1;
                self.in_a_row += 1;
                self.last_problem = problem.clone();
            }
            None => self.in_a_row = 0,
        }
        // 10% or more, without fractions
        let too_big_a_share = self.total >= LAUNCHES_FOR_SHARE && self.failed * 10 >= self.total;
        self.stopped = self.in_a_row >= FAILED_IN_A_ROW || too_big_a_share;
        true
    }
}

/// The launches behind `mutex`, also after another game's thread panicked.
fn lock(mutex: &Mutex<Launches>) -> MutexGuard<'_, Launches> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The wins, draws and losses of a match's games, seen from its engine A. When an engine plays
/// itself they are seen from White.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// The games won.
    wins: usize,
    /// The games drawn.
    draws: usize,
    /// The games lost.
    losses: usize,
}

impl Totals {
    /// The totals of `games`, the games of the match `info`.
    pub fn count(info: &MatchInfo, games: &[GameRecord]) -> Totals {
        let mut totals = Totals::default();
        for game in games {
            // in a match against itself A is always White here
            let a_is_white = game.white() == info.engine_a();
            match game.result() {
                GameResult::Draw => totals.draws += 1,
                GameResult::WhiteWins if a_is_white => totals.wins += 1,
                GameResult::BlackWins if !a_is_white => totals.wins += 1,
                GameResult::WhiteWins | GameResult::BlackWins => totals.losses += 1,
            }
        }
        totals
    }

    /// The games won.
    pub fn wins(&self) -> usize {
        self.wins
    }

    /// The games drawn.
    pub fn draws(&self) -> usize {
        self.draws
    }

    /// The games lost.
    pub fn losses(&self) -> usize {
        self.losses
    }

    /// The points: 1 for a win, a half for a draw.
    pub fn score(&self) -> f64 {
        self.wins as f64 + self.draws as f64 / 2.0
    }
}

/// A seed for a match whose type fixes none: a different one every time. It is small enough to
/// be written as the `seed` of a match type, to draw the same openings again.
pub fn new_seed() -> u64 {
    // the standard library's only source of randomness: the start value of its hash maps
    RandomState::new().build_hasher().finish() >> 1
}
