//! # Matches and their totals (arena, Jira B10: `play_match`, `Totals`, `new_seed`)
//!
//! **What is tested.**
//! - the games: exactly the planned number; two in a row share an opening with the colors
//!   swapped, engine A is White first; the opening list starts over when it is used up; what the
//!   records carry; the match is saved once, before its games;
//! - openings that cannot be used: none at all, or one that already ends the game;
//! - games at the same time: as many as asked for and never more, a free place is filled at once,
//!   0 counts as 1; new engines for every game; saved in the order the games finish;
//! - failed launches: one second try, then the game is left out; three in a row stop the match,
//!   and so do 10% or more of all launches, looked at from the 30th launch on;
//! - a store that fails stops the match;
//! - a game lost by a crash, an illegal move or on time is a normal loss;
//! - the totals: by engine, not by color, and by color when an engine plays itself.
//!
//! **How it works.** No program is started. A `World` makes the engines of a test: it decides
//! which launches fail, answers for the engines when they are asked, and writes down everything
//! that happens, also in the store. If a test says nothing else, the side to move gives no move,
//! so a game is over after one question and Black wins it.
//!
//! **Counting launches.** Only one of the two engines ever fails in a test. It is made in every
//! launch, so its number of calls to `make` is the number of launches. Where the exact number
//! matters, one game is played at a time.
//!
//! **No test hangs.** A match runs on another thread and has `TIMEOUT` to end. A player that
//! waits for something gives up after `PATIENCE`, which fails the test.
//!
//! Run only these tests with `cargo test -p arena --test matches_tests`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use arena::engines::{EngineRegistry, RegistryError};
use arena::game::{Clock, GameError, Player, SideTime, TimeControl, play_game};
use arena::matches::{MatchError, MatchSetup, Totals, new_seed, play_match};
use arena::openings::Opening;
use arena::sqlite_store::SqliteStore;
use arena::store::{
    GameId, GameRecord, GameResult, MatchId, MatchInfo, PlayedMove, Reason, Store, StoreError,
};
use board::movegen::legal_moves;
use board::moves::{Move, QUIET};
use board::position::{Position, START_FEN};
use board::square::square_from_name;

/// The first engine of the matches.
const A: &str = "Ivory";

/// The second engine of the matches.
const B: &str = "Ebony";

/// The id the memory store gives its first match: not 1, so that a made-up id is noticed.
const FIRST_MATCH: i64 = 41;

/// How long a match may take before its test fails.
const TIMEOUT: Duration = Duration::from_secs(60);

/// How long a player waits for something that has to happen before it gives up.
const PATIENCE: Duration = Duration::from_secs(15);

/// How long a test watches for something that must not happen.
const WATCH: Duration = Duration::from_millis(60);

/// Fool's mate: Black wins.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// Three openings of different lengths, so that a game's opening is known by its length.
const THREE_OPENINGS: [&[&str]; 3] = [&[], &["e2e4"], &["d2d4", "d7d5"]];

// ---------- openings ----------

/// The legal move of `pos` written `text`.
fn legal(pos: &Position, text: &str) -> Move {
    let moves = legal_moves(&mut pos.clone());
    *moves
        .as_slice()
        .iter()
        .find(|mv| mv.to_string() == text)
        .unwrap_or_else(|| panic!("{text} must be legal in {}", pos.to_fen()))
}

/// The opening that plays `moves` from the start position.
fn opening(moves: &[&str]) -> Opening {
    let start = Position::from_fen(START_FEN).expect("the start position is a position");
    let mut pos = start.clone();
    let mut played = Vec::new();
    for text in moves {
        let mv = legal(&pos, text);
        pos.make_move(mv);
        played.push(mv);
    }
    Opening::new(start, played)
}

/// The openings with these moves.
fn openings(all: &[&[&str]]) -> Vec<Opening> {
    all.iter().map(|moves| opening(moves)).collect()
}

/// The moves of `opening` as text.
fn opening_text(opening: &Opening) -> String {
    let moves: Vec<String> = opening.moves().iter().map(Move::to_string).collect();
    moves.join(" ")
}

// ---------- the world: what happens in a test ----------

/// One thing that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    /// An engine was asked for by name.
    Make(String),
    /// The player with this number was asked for a move.
    Asked(usize),
    /// A match was saved, or was refused by the store.
    NewMatch,
    /// A game was saved.
    Saved,
    /// The store refused a game.
    Refused,
}

/// How a launch fails.
#[derive(Clone, Copy, Debug)]
enum Fault {
    /// The engine cannot be made.
    Make,
    /// The engine is made but is not ready for the new game.
    NewGame,
}

/// A question to a player, as the answers of a test see it.
struct Question<'a> {
    /// The name of the player that is asked.
    name: &'a str,
    /// The position it is asked about.
    pos: &'a Position,
    /// The opening's moves and every move since.
    moves: &'a [Move],
}

/// Gives the answer to a question. It may wait for something in the world first.
type Answers = dyn Fn(&World, &Question) -> Option<Move> + Send + Sync;

/// What is known at one moment.
#[derive(Default)]
struct State {
    /// Everything that happened, in order.
    events: Vec<Event>,
    /// How many players were made.
    players: usize,
    /// How many times each engine was asked for.
    makes: HashMap<String, usize>,
    /// How many launches failed.
    faults: usize,
    /// How many players are being asked right now.
    running: usize,
    /// The most players that were asked at the same time.
    most_running: usize,
    /// True once a player waited longer than `PATIENCE`.
    gave_up: bool,
}

impl State {
    /// How many times `event` happened.
    fn count(&self, event: &Event) -> usize {
        self.events.iter().filter(|&seen| seen == event).count()
    }

    /// How many questions were asked.
    fn questions(&self) -> usize {
        let asked = |event: &&Event| matches!(event, Event::Asked(_));
        self.events.iter().filter(asked).count()
    }
}

/// The engines of a test and everything that happens to them.
struct World {
    state: Mutex<State>,
    /// Told on every change of the state.
    changed: Condvar,
    /// The engine that fails.
    failing: &'static str,
    /// The launches that fail, counted from 1, and how.
    faults: HashMap<usize, Fault>,
    /// True when a launch may only fail once a game is being played.
    faults_need_a_game: bool,
    /// What the players answer.
    answers: Box<Answers>,
}

impl World {
    /// A world whose players answer with `answers` and in which every launch works.
    fn new(
        answers: impl Fn(&World, &Question) -> Option<Move> + Send + Sync + 'static,
    ) -> Arc<World> {
        World::with_faults(A, HashMap::new(), answers)
    }

    /// A world whose players never give a move: every game is one question long.
    fn quick() -> Arc<World> {
        World::new(|_, _| None)
    }

    /// A quick world in which the launches `launches` fail, since engine A is not ready.
    fn failing_at(launches: &[usize]) -> Arc<World> {
        let faults = launches.iter().map(|&at| (at, Fault::NewGame)).collect();
        World::with_faults(A, faults, |_, _| None)
    }

    /// A world in which `failing` fails in the launches of `faults`.
    fn with_faults(
        failing: &'static str,
        faults: HashMap<usize, Fault>,
        answers: impl Fn(&World, &Question) -> Option<Move> + Send + Sync + 'static,
    ) -> Arc<World> {
        Arc::new(World {
            state: Mutex::default(),
            changed: Condvar::new(),
            failing,
            faults,
            faults_need_a_game: false,
            answers: Box::new(answers),
        })
    }

    /// The state, locked.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the state is not poisoned")
    }

    /// Changes the state and tells everybody who waits.
    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let result = change(&mut self.state());
        self.changed.notify_all();
        result
    }

    /// Writes down `event`.
    fn happened(&self, event: Event) {
        self.change(|state| state.events.push(event));
    }

    /// Waits up to `time` for `ready`, and says whether it came.
    fn wait(&self, time: Duration, ready: impl Fn(&State) -> bool) -> bool {
        let state = self.state();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, time, |state| !ready(state) && !state.gave_up)
            .expect("the state is not poisoned");
        ready(&state)
    }

    /// Waits for `ready`, which has to happen. After `PATIENCE` everybody gives up, and the
    /// test fails.
    fn wait_for(&self, ready: impl Fn(&State) -> bool) {
        if !self.wait(PATIENCE, ready) {
            self.change(|state| state.gave_up = true);
        }
    }

    /// How many launches were started: how often the engine that can fail was asked for.
    fn launches(&self) -> usize {
        self.makes(self.failing)
    }

    /// How often the engine called `name` was asked for.
    fn makes(&self, name: &str) -> usize {
        self.state().makes.get(name).copied().unwrap_or(0)
    }
}

/// What a launch that fails says. The number is the launch's.
fn fault_text(launch: usize) -> String {
    format!("broken in launch <{launch}>")
}

/// The registry of the two engines of a world.
struct FakeEngines(Arc<World>);

impl EngineRegistry for FakeEngines {
    /// Both engines.
    fn names(&self) -> Vec<String> {
        vec![A.to_string(), B.to_string()]
    }

    /// A new player called `name`, unless this launch fails at this point.
    fn make(&self, name: &str) -> Result<Box<dyn Player + Send>, RegistryError> {
        let world = &self.0;
        let (number, nth) = world.change(|state| {
            state.events.push(Event::Make(name.to_string()));
            state.players += 1;
            let makes = state.makes.entry(name.to_string()).or_default();
            *makes += 1;
            (state.players, *makes)
        });
        let fault = match name == world.failing {
            true => world.faults.get(&nth).copied(),
            false => None,
        };
        if let Some(Fault::Make) = fault {
            world.change(|state| state.faults += 1);
            return Err(RegistryError::new(name, &fault_text(nth)));
        }
        Ok(Box::new(FakePlayer {
            world: Arc::clone(world),
            name: name.to_string(),
            number,
            fault: fault.map(|_| fault_text(nth)),
        }))
    }
}

/// A player that answers what its world says.
struct FakePlayer {
    world: Arc<World>,
    name: String,
    /// Its own number: no two players share one.
    number: usize,
    /// What it says when it is told a new game starts, if it is not ready for it.
    fault: Option<String>,
}

impl Player for FakePlayer {
    /// The name it was made with.
    fn name(&self) -> &str {
        &self.name
    }

    /// Ready, unless its launch is one that fails.
    fn new_game(&mut self) -> Result<(), String> {
        match &self.fault {
            Some(problem) => {
                if self.world.faults_need_a_game {
                    self.world.wait_for(|state| state.questions() > 0);
                }
                self.world.change(|state| state.faults += 1);
                Err(problem.clone())
            }
            None => Ok(()),
        }
    }

    /// The world's answer. The question counts as running until it is answered.
    fn next_move(
        &mut self,
        pos: &Position,
        _start: &Position,
        moves: &[Move],
        _clock: Option<Clock>,
    ) -> Option<Move> {
        self.world.change(|state| {
            state.events.push(Event::Asked(self.number));
            state.running += 1;
            state.most_running = state.most_running.max(state.running);
        });
        let question = Question {
            name: &self.name,
            pos,
            moves,
        };
        let answer = (self.world.answers)(&self.world, &question);
        self.world.change(|state| state.running -= 1);
        answer
    }
}

// ---------- the store ----------

/// A store in memory that writes down what happens to it in the world.
struct MemoryStore {
    world: Arc<World>,
    matches: Vec<MatchInfo>,
    games: Vec<(MatchId, GameRecord)>,
    /// True when a match cannot be saved.
    refuses_matches: bool,
    /// The games from this one on (counted from 1) cannot be saved.
    refuses_games_from: Option<usize>,
}

impl MemoryStore {
    /// An empty store that keeps everything.
    fn new(world: &Arc<World>) -> MemoryStore {
        MemoryStore {
            world: Arc::clone(world),
            matches: Vec::new(),
            games: Vec::new(),
            refuses_matches: false,
            refuses_games_from: None,
        }
    }

    /// The place of the match `id` in the list, or an error when there is none.
    fn place(&self, id: MatchId) -> Result<usize, StoreError> {
        usize::try_from(id.number() - FIRST_MATCH)
            .ok()
            .filter(|&place| place < self.matches.len())
            .ok_or_else(|| StoreError::new("no such match"))
    }

    /// The saved games without their match.
    fn records(&self) -> Vec<GameRecord> {
        self.games.iter().map(|(_, game)| game.clone()).collect()
    }
}

/// The error of a memory store that refuses.
fn disk_is_full() -> StoreError {
    StoreError::new("the disk is full")
}

impl Store for MemoryStore {
    fn new_match(&mut self, info: &MatchInfo) -> Result<MatchId, StoreError> {
        self.world.happened(Event::NewMatch);
        if self.refuses_matches {
            return Err(disk_is_full());
        }
        self.matches.push(info.clone());
        Ok(MatchId::new(FIRST_MATCH + self.matches.len() as i64 - 1))
    }

    fn save_game(&mut self, id: MatchId, game: &GameRecord) -> Result<GameId, StoreError> {
        self.place(id)?;
        if self
            .refuses_games_from
            .is_some_and(|from| self.games.len() + 1 >= from)
        {
            self.world.happened(Event::Refused);
            return Err(disk_is_full());
        }
        self.games.push((id, game.clone()));
        self.world.happened(Event::Saved);
        Ok(GameId::new(self.games.len() as i64))
    }

    fn match_info(&self, id: MatchId) -> Result<MatchInfo, StoreError> {
        Ok(self.matches[self.place(id)?].clone())
    }

    fn match_games(&self, id: MatchId) -> Result<Vec<GameRecord>, StoreError> {
        self.place(id)?;
        let games = self.games.iter().filter(|(of, _)| *of == id);
        Ok(games.map(|(_, game)| game.clone()).collect())
    }

    fn game(&self, id: GameId) -> Result<GameRecord, StoreError> {
        usize::try_from(id.number() - 1)
            .ok()
            .and_then(|place| self.games.get(place))
            .map(|(_, game)| game.clone())
            .ok_or_else(|| StoreError::new("no such game"))
    }

    fn games(&self) -> Result<Vec<GameRecord>, StoreError> {
        Ok(self.records())
    }
}

// ---------- playing a match ----------

/// What is saved about a match of `games` games between A and B.
fn info(games: usize) -> MatchInfo {
    MatchInfo::new("heu", A, B, games, Some(7))
}

/// A match of `games` games from the three openings, without clocks.
fn setup(games: usize, parallel_games: usize) -> MatchSetup {
    MatchSetup::new(info(games), openings(&THREE_OPENINGS), None, parallel_games)
}

/// Plays the match of `setup` in `world` with `store`, on another thread, and gives the answer
/// and the store. Fails when the match does not end in time or a player gave up waiting.
fn play_in<S: Store + Send + 'static>(
    setup: MatchSetup,
    world: &Arc<World>,
    mut store: S,
) -> (Result<MatchId, MatchError>, S) {
    let engines = FakeEngines(Arc::clone(world));
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let answer = play_match(&setup, &engines, &mut store);
        let _ = sender.send((answer, store));
    });
    let played = match receiver.recv_timeout(TIMEOUT) {
        Ok(played) => played,
        Err(RecvTimeoutError::Timeout) => panic!("the match did not end within {TIMEOUT:?}"),
        // the match panicked: fail this test with the same message
        Err(RecvTimeoutError::Disconnected) => match worker.join() {
            Err(failure) => std::panic::resume_unwind(failure),
            Ok(()) => panic!("the match ended without an answer"),
        },
    };
    assert!(
        !world.state().gave_up,
        "a player waited {PATIENCE:?} for something that did not happen"
    );
    played
}

/// Plays the match of `setup` in `world` with a new memory store.
fn play(setup: MatchSetup, world: &Arc<World>) -> (Result<MatchId, MatchError>, MemoryStore) {
    play_in(setup, world, MemoryStore::new(world))
}

/// Plays a match that must reach its end, and gives its saved games.
fn play_to_the_end(setup: MatchSetup, world: &Arc<World>) -> Vec<GameRecord> {
    let (answer, store) = play(setup, world);
    assert_eq!(answer, Ok(MatchId::new(FIRST_MATCH)));
    store.records()
}

/// Checks that `answer` says the first match was stopped by launches, the last one that failed
/// being launch number `last`.
fn assert_stopped(answer: &Result<MatchId, MatchError>, last: usize) {
    match answer {
        Err(MatchError::Launches { id, problem }) => {
            assert_eq!(*id, MatchId::new(FIRST_MATCH));
            assert!(
                problem.contains(&fault_text(last)),
                "the problem must be the one of launch {last}: {problem}"
            );
        }
        other => panic!("the match must be stopped by its launches, but: {other:?}"),
    }
}

/// The opening (its number of moves) and White of each game.
fn pairings(games: &[GameRecord]) -> Vec<(usize, &str)> {
    games
        .iter()
        .map(|game| (game.opening().moves().len(), game.white()))
        .collect()
}

/// Everything of a game but its times, as one text.
fn summary(game: &GameRecord) -> String {
    let moves: Vec<String> = game.moves().iter().map(|mv| mv.mv().to_string()).collect();
    format!(
        "{} - {} [{}] {} {:?} {:?}",
        game.white(),
        game.black(),
        opening_text(game.opening()),
        moves.join(" "),
        game.result(),
        game.reason()
    )
}

/// The summaries of `games`, sorted, to compare games played in any order.
fn sorted_summaries(games: &[GameRecord]) -> Vec<String> {
    let mut summaries: Vec<String> = games.iter().map(summary).collect();
    summaries.sort();
    summaries
}

/// A player that plays on until 12 moves are on the board, then gives no move. Its move depends
/// only on the moves so far.
fn wander(question: &Question) -> Option<Move> {
    if question.moves.len() >= 12 {
        return None;
    }
    let mut moves = legal_moves(&mut question.pos.clone()).as_slice().to_vec();
    moves.sort_by_key(Move::to_string);
    let mixed = question.moves.iter().fold(7usize, |sum, mv| {
        sum * 31 % 10_007 + usize::from(mv.from()) + 3 * usize::from(mv.to())
    });
    Some(moves[mixed % moves.len()])
}

// ---------- the games of a match ----------

// 1. A match plays exactly the planned number of games, and gives the id it was saved under.
#[test]
fn a_match_plays_exactly_the_planned_games() {
    for games in [1, 2, 5, 12] {
        for parallel_games in [1, 4] {
            let world = World::quick();
            let (answer, store) = play(setup(games, parallel_games), &world);
            assert_eq!(answer, Ok(MatchId::new(FIRST_MATCH)));
            assert_eq!(store.games.len(), games, "{parallel_games} at a time");
            assert!(store.games.iter().all(|(id, _)| Ok(*id) == answer));
        }
    }
}

// 2. Two games in a row share an opening: A is White in the first, B in the second.
#[test]
fn two_games_in_a_row_share_an_opening_with_colors_swapped() {
    let games = play_to_the_end(setup(6, 1), &World::quick());
    assert_eq!(
        pairings(&games),
        [(0, A), (0, B), (1, A), (1, B), (2, A), (2, B)]
    );
    for game in &games {
        let expected = if game.white() == A { B } else { A };
        assert_eq!(game.black(), expected);
    }
}

// 3. A match of one game: A is White, from the first opening.
#[test]
fn a_match_of_one_game_has_engine_a_as_white() {
    let games = play_to_the_end(setup(1, 1), &World::quick());
    assert_eq!(pairings(&games), [(0, A)]);
}

// 4. With an odd number of games the last opening is played once, by A as White.
#[test]
fn an_odd_number_of_games_ends_with_engine_a_as_white() {
    let games = play_to_the_end(setup(3, 1), &World::quick());
    assert_eq!(pairings(&games), [(0, A), (0, B), (1, A)]);
}

// 5. After the last opening the list starts over.
#[test]
fn the_opening_list_starts_over_when_it_is_used_up() {
    let setup = MatchSetup::new(info(7), openings(&THREE_OPENINGS[..2]), None, 1);
    let games = play_to_the_end(setup, &World::quick());
    assert_eq!(
        pairings(&games),
        [(0, A), (0, B), (1, A), (1, B), (0, A), (0, B), (1, A)]
    );
}

// 6. With one opening, every game is played from it.
#[test]
fn one_opening_serves_all_games() {
    let setup = MatchSetup::new(info(5), openings(&[&["e2e4"]]), None, 1);
    let games = play_to_the_end(setup, &World::quick());
    assert_eq!(pairings(&games), [(1, A), (1, B), (1, A), (1, B), (1, A)]);
}

// 7. A record has the whole game: opening, time control, moves, result and reason.
#[test]
fn the_records_carry_the_whole_game() {
    let clocks = TimeControl::new(
        SideTime::new(Duration::from_secs(600), Duration::from_secs(1)),
        SideTime::new(Duration::from_secs(300), Duration::ZERO),
        Duration::from_millis(50),
    );
    let world = World::new(|_, question| {
        let text = FOOLS_MATE.get(question.moves.len())?;
        Some(legal(question.pos, text))
    });
    let first_moves = opening(&FOOLS_MATE[..1]);
    let setup = MatchSetup::new(info(2), vec![first_moves.clone()], Some(clocks), 1);
    let games = play_to_the_end(setup, &world);
    assert_eq!(games.len(), 2);
    for game in &games {
        assert_eq!(game.time_control(), Some(clocks));
        assert!(*game.opening() == first_moves);
        let moves: Vec<String> = game.moves().iter().map(|mv| mv.mv().to_string()).collect();
        assert_eq!(moves, FOOLS_MATE[1..]);
        assert_eq!(game.result(), GameResult::BlackWins);
        assert_eq!(game.reason(), Reason::Checkmate);
    }
}

// 8. A match without clocks has games without clocks.
#[test]
fn a_match_without_clocks_has_games_without_clocks() {
    let games = play_to_the_end(setup(2, 1), &World::quick());
    assert!(games.iter().all(|game| game.time_control().is_none()));
}

// 9. The match is saved once, with its facts, before any game is played.
#[test]
fn the_match_is_saved_once_before_its_games() {
    let world = World::quick();
    let setup = setup(4, 2);
    assert_eq!(*setup.info(), info(4));
    let (_, store) = play(setup, &world);
    assert_eq!(store.matches, [info(4)]);
    let state = world.state();
    assert_eq!(state.count(&Event::NewMatch), 1);
    let place = |wanted: fn(&Event) -> bool| state.events.iter().position(wanted);
    assert!(
        place(|event| *event == Event::NewMatch) < place(|event| matches!(event, Event::Asked(_)))
    );
}

// 10. An engine can play a match against itself.
#[test]
fn an_engine_can_play_itself() {
    let world = World::quick();
    let info = MatchInfo::new("heu", A, A, 4, None);
    let setup = MatchSetup::new(info, openings(&THREE_OPENINGS), None, 2);
    let games = play_to_the_end(setup, &world);
    assert_eq!(games.len(), 4);
    assert!(
        games
            .iter()
            .all(|game| game.white() == A && game.black() == A)
    );
    assert_eq!(world.makes(A), 8, "two new engines per game");
}

// ---------- openings that cannot be used ----------

// 11. A match without openings is an error: nothing is saved and nothing is started.
#[test]
fn a_match_without_openings_is_an_error() {
    let world = World::quick();
    let (answer, store) = play(MatchSetup::new(info(2), Vec::new(), None, 1), &world);
    assert_eq!(answer, Err(MatchError::NoOpenings));
    assert!(store.matches.is_empty());
    assert_eq!(world.state().events, []);
}

// 12. An opening after which the game is over is an error with its place, counted from 1:
//     nothing is saved and nothing is started.
#[test]
fn an_opening_that_ends_the_game_is_an_error() {
    for place in 1..=3 {
        let mut list = openings(&THREE_OPENINGS);
        list[place - 1] = opening(&FOOLS_MATE);
        let world = World::quick();
        let (answer, store) = play(MatchSetup::new(info(6), list, None, 2), &world);
        assert_eq!(
            answer,
            Err(MatchError::Opening(GameError::OpeningEndsGame(place)))
        );
        assert!(store.matches.is_empty());
        assert_eq!(world.state().events, []);
    }
}

// ---------- games at the same time ----------

/// A world where every game waits until `wanted` games run, and then a little longer to see
/// whether there are more.
fn crowded(wanted: usize) -> Arc<World> {
    World::new(move |world, _| {
        world.wait_for(|state| state.most_running >= wanted);
        world.wait(WATCH, |state| state.most_running > wanted);
        None
    })
}

// 13. As many games run at the same time as asked for, and never more.
#[test]
fn as_many_games_run_at_once_as_asked_for() {
    for parallel_games in [2, 3, 5] {
        let world = crowded(parallel_games);
        let games = play_to_the_end(setup(12, parallel_games), &world);
        assert_eq!(games.len(), 12);
        assert_eq!(world.state().most_running, parallel_games);
    }
}

// 14. With fewer games than places, all games run at once.
#[test]
fn a_short_match_runs_all_its_games_at_once() {
    let world = crowded(3);
    assert_eq!(play_to_the_end(setup(3, 8), &world).len(), 3);
    assert_eq!(world.state().most_running, 3);
}

// 15. A free place is filled at once: while one long game runs, all other games are played next
//     to it.
#[test]
fn a_free_place_is_filled_while_another_game_still_runs() {
    let world = World::new(|world, question| {
        if question.moves.is_empty() && question.name == A {
            // the first game: it lasts until the seven others are finished and saved
            world.wait_for(|state| state.count(&Event::Saved) == 7);
        }
        None
    });
    let list = openings(&[&[], &["e2e4"], &["d2d4", "d7d5"], &["c2c4", "c7c5", "g1f3"]]);
    let games = play_to_the_end(MatchSetup::new(info(8), list, None, 2), &world);
    assert_eq!(games.len(), 8);
    assert_eq!(pairings(&games)[7], (0, A), "the long game is saved last");
}

// 16. One game at a time, and 0 which counts as 1: a game's engines are made only when the game
//     before it is over.
#[test]
fn one_at_a_time_plays_strictly_one_after_another() {
    for parallel_games in [0, 1] {
        let world = crowded(1);
        play_to_the_end(setup(4, parallel_games), &world);
        let state = world.state();
        assert_eq!(state.most_running, 1);
        // without the store's events: two engines, their game, two engines, their game ...
        let kinds: Vec<&str> = state
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Make(_) => Some("make"),
                Event::Asked(_) => Some("game"),
                _ => None,
            })
            .collect();
        assert_eq!(kinds, ["make", "make", "game"].repeat(4));
    }
}

// 17. Every game gets two newly made engines: no player is in two games.
#[test]
fn every_game_gets_two_new_engines() {
    for parallel_games in [1, 3] {
        let world = World::quick();
        play_to_the_end(setup(9, parallel_games), &world);
        assert_eq!(world.makes(A), 9);
        assert_eq!(world.makes(B), 9);
        let state = world.state();
        let asked: HashSet<usize> = state
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Asked(player) => Some(*player),
                _ => None,
            })
            .collect();
        // each game asks one player once
        assert_eq!(state.questions(), 9);
        assert_eq!(asked.len(), 9, "nine games, nine different players");
    }
}

// 18. The records of games played at the same time are not mixed up: they are the same games as
//     when each one is played alone.
#[test]
fn games_played_at_the_same_time_are_not_mixed_up() {
    let firsts = [
        "a2a3", "b2b3", "c2c3", "d2d3", "e2e3", "f2f3", "g2g3", "h2h3", "a2a4", "b2b4",
    ];
    let list: Vec<Opening> = firsts.iter().map(|&first| opening(&[first])).collect();
    let mut alone = Vec::new();
    for opening in &list {
        for (white, black) in [(A, B), (B, A)] {
            let engines = FakeEngines(World::new(|_, question| wander(question)));
            let mut white = engines.make(white).expect("the player is made");
            let mut black = engines.make(black).expect("the player is made");
            let game = play_game(white.as_mut(), black.as_mut(), opening, None);
            alone.push(game.expect("the game is played"));
        }
    }

    let world = World::new(|_, question| {
        // let the other games go on between two moves
        thread::yield_now();
        wander(question)
    });
    let games = play_to_the_end(MatchSetup::new(info(20), list, None, 4), &world);
    assert_eq!(sorted_summaries(&games), sorted_summaries(&alone));
}

// 19. Games are saved in the order they finish, not in the order they started.
#[test]
fn games_are_saved_in_the_order_they_finish() {
    let order = [(1, B), (0, B), (0, A), (1, A)];
    let world = World::new(move |world, question| {
        let game = (question.moves.len(), question.name);
        let place = order
            .iter()
            .position(|&(length, white)| match length % 2 {
                // after one move Black is asked, who is not the player the list names
                1 => game.0 == 1 && game.1 != white,
                _ => game == (length, white),
            })
            .expect("the game is one of the four");
        // finish only when the games before it in the list are saved
        world.wait_for(|state| state.count(&Event::Saved) >= place);
        None
    });
    let games = play_to_the_end(setup(4, 4), &world);
    assert_eq!(pairings(&games), order);
}

// ---------- failed launches ----------

// 20. A launch fails when an engine cannot be made and when it is not ready for the new game,
//     whichever of the two engines it is: the game is tried again with new engines and played.
#[test]
fn a_game_that_fails_to_launch_is_tried_again() {
    for failing in [A, B] {
        for fault in [Fault::Make, Fault::NewGame] {
            let world = World::with_faults(failing, HashMap::from([(1, fault)]), |_, _| None);
            let games = play_to_the_end(setup(2, 1), &world);
            assert_eq!(pairings(&games), [(0, A), (0, B)], "{failing} {fault:?}");
            assert_eq!(world.launches(), 3, "{failing} {fault:?}");
        }
    }
}

// 21. The second try has the opening and the colors of the first.
#[test]
fn the_second_try_keeps_the_opening_and_the_colors() {
    // launch 4 is the first try of the fourth game, launch 7 of the sixth
    let world = World::failing_at(&[4, 7]);
    let games = play_to_the_end(setup(6, 1), &world);
    assert_eq!(
        pairings(&games),
        [(0, A), (0, B), (1, A), (1, B), (2, A), (2, B)]
    );
    assert_eq!(world.launches(), 8);
}

// 22. When the second try fails too the game is left out: there is no third try, and the games
//     after it keep their openings and colors.
#[test]
fn a_game_that_fails_twice_is_left_out() {
    let world = World::failing_at(&[1, 2]);
    let games = play_to_the_end(setup(4, 1), &world);
    assert_eq!(pairings(&games), [(0, B), (1, A), (1, B)]);
    assert_eq!(world.launches(), 5);
}

// 23. Three failed launches in a row stop the match, over two games. Nothing more is started.
#[test]
fn three_failed_launches_in_a_row_stop_the_match() {
    let world = World::failing_at(&[1, 2, 3]);
    let (answer, store) = play(setup(10, 1), &world);
    assert_stopped(&answer, 3);
    assert_eq!(world.launches(), 3);
    assert_eq!(store.matches, [info(10)], "the match itself is kept");
    assert!(store.games.is_empty());
}

// 24. A match stopped later keeps the games it finished.
#[test]
fn a_stopped_match_keeps_its_finished_games() {
    let world = World::failing_at(&[4, 5, 6]);
    let (answer, store) = play(setup(10, 1), &world);
    assert_stopped(&answer, 6);
    assert_eq!(world.launches(), 6);
    assert_eq!(pairings(&store.records()), [(0, A), (0, B), (1, A)]);
}

// 25. Both kinds of failure count for the three in a row.
#[test]
fn both_kinds_of_failure_count_together() {
    let faults = HashMap::from([(2, Fault::Make), (3, Fault::NewGame), (4, Fault::Make)]);
    let world = World::with_faults(B, faults, |_, _| None);
    let (answer, store) = play(setup(10, 1), &world);
    assert_stopped(&answer, 4);
    assert_eq!(world.launches(), 4);
    assert_eq!(store.games.len(), 1);
}

// 26. A launch that works starts the count of three again.
#[test]
fn a_launch_that_works_starts_the_row_again() {
    let world = World::failing_at(&[1, 2, 4, 5, 7]);
    let games = play_to_the_end(setup(6, 1), &world);
    // the first and the third game are left out
    assert_eq!(pairings(&games), [(0, B), (1, B), (2, A), (2, B)]);
    assert_eq!(world.launches(), 9);
}

// 27. 3 failures stop the match at launch 30, where they are 10%, and not before. It does not
//     matter that launch 30 itself worked: its game is kept too.
#[test]
fn ten_percent_failed_launches_stop_the_match_at_launch_30() {
    let world = World::failing_at(&[5, 15, 25]);
    let (answer, store) = play(setup(60, 1), &world);
    assert_stopped(&answer, 25);
    assert_eq!(world.launches(), 30);
    assert_eq!(store.games.len(), 27);
}

// 28. The same when launch 30 is the third that fails: its game is not tried again.
#[test]
fn a_failure_in_launch_30_can_stop_the_match() {
    let world = World::failing_at(&[5, 15, 30]);
    let (answer, store) = play(setup(60, 1), &world);
    assert_stopped(&answer, 30);
    assert_eq!(world.launches(), 30);
    assert_eq!(store.games.len(), 27);
}

// 29. Many failures, never three in a row: a match that needs 29 launches ends normally.
#[test]
fn failures_do_not_count_as_a_share_before_launch_30() {
    // two launches fail, the third works: every other game is left out
    let failed: Vec<usize> = (1..=29).filter(|launch| launch % 3 != 0).collect();
    let world = World::failing_at(&failed);
    let games = play_to_the_end(setup(19, 1), &world);
    assert_eq!(world.launches(), 29);
    assert_eq!(games.len(), 9);
}

// 30. The same failures in a longer match stop it at launch 30.
#[test]
fn many_failures_stop_a_longer_match_at_launch_30() {
    let failed: Vec<usize> = (1..=60).filter(|launch| launch % 3 != 0).collect();
    let world = World::failing_at(&failed);
    let (answer, store) = play(setup(40, 1), &world);
    assert_stopped(&answer, 29);
    assert_eq!(world.launches(), 30);
    assert_eq!(store.games.len(), 10);
}

// 31. Just under 10% goes on: 2 of 30, then 3 of 31 and fewer until the end.
#[test]
fn just_under_ten_percent_goes_on() {
    let world = World::failing_at(&[5, 15, 31]);
    let games = play_to_the_end(setup(40, 1), &world);
    assert_eq!(world.launches(), 43);
    assert_eq!(games.len(), 40);
}

// 32. The share is looked at after every launch from the 30th on: 4 of 40 stops the match.
#[test]
fn ten_percent_stops_the_match_after_launch_30_too() {
    let world = World::failing_at(&[5, 15, 31, 40]);
    let (answer, store) = play(setup(60, 1), &world);
    assert_stopped(&answer, 40);
    assert_eq!(world.launches(), 40);
    assert_eq!(store.games.len(), 36);
}

// 33. When the match is stopped while another game is still played, that game is finished and
//     saved, and no new one starts.
#[test]
fn a_game_that_runs_when_the_match_stops_is_finished_and_saved() {
    // the first launch of engine A works and all others fail, so one game is played: it goes on
    // until three launches failed, and a little longer so that the match is stopped by then
    let faults = (2..=60).map(|launch| (launch, Fault::NewGame)).collect();
    let mut world = World::with_faults(A, faults, |world, _| {
        world.wait_for(|state| state.faults >= 3);
        world.wait(Duration::from_millis(300), |state| state.faults > 3);
        None
    });
    // the launches fail while the game runs, not before it
    Arc::get_mut(&mut world)
        .expect("nobody else has the world yet")
        .faults_need_a_game = true;
    let (answer, store) = play(setup(20, 2), &world);
    match answer {
        Err(MatchError::Launches { id, problem }) => {
            assert_eq!(id, MatchId::new(FIRST_MATCH));
            assert!(problem.contains(&fault_text(4)), "{problem}");
        }
        other => panic!("the match must be stopped by its launches, but: {other:?}"),
    }
    assert_eq!(store.games.len(), 1, "the running game is saved");
    assert_eq!(world.launches(), 4, "one that worked, three that failed");
}

// ---------- a store that fails ----------

// 34. A match that cannot be saved is an error, and no engine is started for it.
#[test]
fn a_match_that_cannot_be_saved_is_an_error() {
    let world = World::quick();
    let mut store = MemoryStore::new(&world);
    store.refuses_matches = true;
    let (answer, store) = play_in(setup(4, 2), &world, store);
    assert_eq!(answer, Err(MatchError::Store(disk_is_full())));
    assert!(store.games.is_empty());
    assert_eq!(world.state().events, [Event::NewMatch]);
}

// 35. A game that cannot be saved ends the match with the store's error. The games before it are
//     kept, and no new game starts: only one that was already starting may still be played.
#[test]
fn a_game_that_cannot_be_saved_ends_the_match() {
    for parallel_games in [1, 3] {
        let world = World::new(|world, _| {
            if world.state().count(&Event::Refused) > 0 {
                // a game after the refusal takes long, so that the match has time to stop
                world.wait(Duration::from_millis(400), |_| false);
            }
            None
        });
        let mut store = MemoryStore::new(&world);
        store.refuses_games_from = Some(3);
        let (answer, store) = play_in(setup(40, parallel_games), &world, store);
        assert_eq!(answer, Err(MatchError::Store(disk_is_full())));
        assert_eq!(store.games.len(), 2);
        let state = world.state();
        let refused = state
            .events
            .iter()
            .position(|event| *event == Event::Refused)
            .expect("a game was refused");
        let made_later = state.events[refused..]
            .iter()
            .filter(|event| matches!(event, Event::Make(_)))
            .count();
        assert!(
            made_later <= 2 * parallel_games,
            "{made_later} engines were made after the game was refused"
        );
    }
}

// ---------- games that are lost, not failed ----------

/// Checks that a match of 40 games that all end in `reason` reaches its end in 40 launches.
fn assert_normal_losses(world: &Arc<World>, time_control: Option<TimeControl>, reason: Reason) {
    let setup = MatchSetup::new(info(40), openings(&THREE_OPENINGS), time_control, 1);
    let games = play_to_the_end(setup, world);
    assert_eq!(games.len(), 40);
    assert!(games.iter().all(|game| game.reason() == reason));
    assert_eq!(world.launches(), 40, "no game is tried again");
}

// 36. An engine that gives no move (a crash) loses its game, which is not a failed launch.
#[test]
fn a_crash_in_a_game_is_a_normal_loss() {
    assert_normal_losses(&World::quick(), None, Reason::NoMove);
}

// 37. The same for a move that is not legal.
#[test]
fn an_illegal_move_is_a_normal_loss() {
    let square = |name: &str| square_from_name(name).expect("a square");
    let illegal = Move::new(square("a1"), square("h8"), QUIET);
    let world = World::new(move |_, _| Some(illegal));
    assert_normal_losses(&world, None, Reason::IllegalMove);
}

// 38. The same for an engine that runs out of time.
#[test]
fn a_timeout_is_a_normal_loss() {
    let world = World::new(|_, question| {
        thread::sleep(Duration::from_millis(3));
        wander(question)
    });
    let side = SideTime::new(Duration::from_millis(1), Duration::ZERO);
    let clocks = TimeControl::new(side, side, Duration::ZERO);
    assert_normal_losses(&world, Some(clocks), Reason::Timeout);
}

// ---------- totals ----------

/// A game without moves between `white` and `black` that ended this way.
fn ended(white: &str, black: &str, result: GameResult, reason: Reason) -> GameRecord {
    let no_moves: Vec<PlayedMove> = Vec::new();
    GameRecord::new(white, black, opening(&[]), None, no_moves, result, reason)
}

/// Checks the wins, draws, losses and score of `totals`.
fn assert_totals(totals: Totals, wins: usize, draws: usize, losses: usize, score: f64) {
    assert_eq!(
        (totals.wins(), totals.draws(), totals.losses()),
        (wins, draws, losses)
    );
    // halves are exact in an f64
    assert_eq!(totals.score(), score);
}

// 39. Wins and losses are those of engine A, whichever color it had.
#[test]
fn totals_are_by_engine_and_not_by_color() {
    use GameResult::{BlackWins, Draw, WhiteWins};
    let games = [
        ended(A, B, WhiteWins, Reason::Checkmate),
        ended(B, A, BlackWins, Reason::Checkmate),
        ended(B, A, BlackWins, Reason::Checkmate),
        ended(A, B, BlackWins, Reason::Checkmate),
        ended(B, A, WhiteWins, Reason::Checkmate),
        ended(A, B, Draw, Reason::Stalemate),
        ended(B, A, Draw, Reason::Repetition),
        ended(B, A, Draw, Reason::FiftyMoves),
    ];
    assert_totals(Totals::count(&info(8), &games), 3, 3, 2, 4.5);
    // the same games seen from the other engine
    let from_b = MatchInfo::new("heu", B, A, 8, Some(7));
    assert_totals(Totals::count(&from_b, &games), 2, 3, 3, 3.5);
}

// 40. When an engine plays itself the totals are White's.
#[test]
fn totals_of_an_engine_against_itself_are_whites() {
    use GameResult::{BlackWins, Draw, WhiteWins};
    let games = [
        ended(A, A, WhiteWins, Reason::Checkmate),
        ended(A, A, WhiteWins, Reason::Timeout),
        ended(A, A, BlackWins, Reason::Checkmate),
        ended(A, A, Draw, Reason::Stalemate),
    ];
    let info = MatchInfo::new("heu", A, A, 4, None);
    assert_totals(Totals::count(&info, &games), 2, 1, 1, 2.5);
}

// 41. No games give zeros.
#[test]
fn no_games_give_zeros() {
    assert_totals(Totals::count(&info(6), &[]), 0, 0, 0, 0.0);
    assert_eq!(Totals::count(&info(6), &[]), Totals::default());
}

// 42. Only the games that are there count, not the planned number.
#[test]
fn only_the_given_games_count() {
    let games = [ended(A, B, GameResult::WhiteWins, Reason::Checkmate)];
    assert_totals(Totals::count(&info(200), &games), 1, 0, 0, 1.0);
}

// 43. Every way to lose is a loss, and every way to draw is a draw.
#[test]
fn every_reason_counts() {
    let losses = [
        Reason::Checkmate,
        Reason::IllegalMove,
        Reason::NoMove,
        Reason::Timeout,
    ];
    for reason in losses {
        let lost = [ended(A, B, GameResult::BlackWins, reason)];
        assert_totals(Totals::count(&info(1), &lost), 0, 0, 1, 0.0);
        let won = [ended(B, A, GameResult::BlackWins, reason)];
        assert_totals(Totals::count(&info(1), &won), 1, 0, 0, 1.0);
    }
    let draws = [
        Reason::Stalemate,
        Reason::FiftyMoves,
        Reason::Repetition,
        Reason::InsufficientMaterial,
    ];
    for reason in draws {
        let drawn = [ended(A, B, GameResult::Draw, reason)];
        assert_totals(Totals::count(&info(1), &drawn), 0, 1, 0, 0.5);
    }
}

/// The folder of the database test. It is removed when the test ends, also when it fails.
struct DbFolder(PathBuf);

impl Drop for DbFolder {
    /// Removes the folder and everything in it.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// 44. A match played into a database file gives the same totals when it is read back later.
#[test]
fn a_saved_match_gives_the_same_totals_when_read_back() {
    // engine B gives up at once; A plays on, so A wins all games but those where it is asked
    // first after the opening: it gives up there too when the opening has no moves
    let world = World::new(|_, question| match question.name == A {
        true if !question.moves.is_empty() => wander(question),
        _ => None,
    });
    let folder =
        DbFolder(std::env::temp_dir().join(format!("arena_matches_tests_{}", std::process::id())));
    let _ = fs::remove_dir_all(&folder.0);
    let file = folder.0.join("games.db");
    let store = SqliteStore::open(&file).expect("the database must open");
    let (answer, store) = play_in(setup(6, 2), &world, store);
    let id = answer.expect("the match must reach its end");
    let games = store.match_games(id).expect("the games are saved");
    let totals = Totals::count(&info(6), &games);
    drop(store);

    let store = SqliteStore::open(&file).expect("the database must open again");
    let kept_info = store.match_info(id).expect("the match is saved");
    let kept_games = store.match_games(id).expect("the games are saved");
    drop(store);
    assert_eq!(kept_info, info(6));
    assert_eq!(kept_games.len(), 6);
    assert_eq!(Totals::count(&kept_info, &kept_games), totals);
    // only the very first game is lost by A
    assert_totals(totals, 5, 0, 1, 5.0);
}

// ---------- seeds ----------

// 45. New seeds are different every time, also when they are asked for one right after another.
#[test]
fn new_seeds_are_different() {
    let started = Instant::now();
    let seeds: HashSet<u64> = (0..5).map(|_| new_seed()).collect();
    assert_eq!(seeds.len(), 5, "asked within {:?}", started.elapsed());
}
