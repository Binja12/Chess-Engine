//! The `uci` binary: the engine named on the command line (`uci random` or `uci ab`, or the random
//! engine when no name is given), speaking UCI on stdin and stdout. Chess GUIs (Cute Chess) and
//! lichess-bot start it and talk to it through pipes.

use std::io::{self, BufReader};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use engine_ab::AbEngine;
use engine_api::Engine;
use engine_random::RandomEngine;

/// A function that makes a new engine.
// a plain function pointer: calling it builds the engine
type MakeEngine = fn() -> Box<dyn Engine>;

/// The engines this binary can run: the name each one is called by on the command line, and the
/// function that makes it. A new engine is one more line here.
const ENGINES: [(&str, MakeEngine); 2] = [("random", random_engine), ("ab", ab_engine)];

/// The engine run when no name is given.
const DEFAULT_ENGINE: &str = "random";

/// Runs the engine named by the command line argument (the random engine without one) until
/// `quit` or the end of the input. An unknown name, or more than one argument, only prints on
/// stderr what the binary accepts, and exits with code 2.
fn main() -> ExitCode {
    // the first arg is the program's own path, skip it
    let args: Vec<String> = std::env::args().skip(1).collect();
    // no name, one name, or too many
    let name = match args.as_slice() {
        [] => DEFAULT_ENGINE,
        [name] => name.as_str(),
        _ => return usage("more than one argument"),
    };
    // unknown name: print the usage and exit
    let Some(mut engine) = engine_named(name) else {
        return usage(&format!("there is no engine called {name:?}"));
    };
    match uci::run(
        // not `stdin().lock()`: a lock cannot move to the thread that reads the input
        BufReader::new(io::stdin()),
        &mut io::stdout().lock(),
        // lend the boxed engine as a plain &mut dyn Engine
        engine.as_mut(),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("uci: {error}");
            ExitCode::FAILURE
        }
    }
}

/// A new engine of the kind called `name` (in any case), or `None` when there is no such engine.
fn engine_named(name: &str) -> Option<Box<dyn Engine>> {
    ENGINES
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        // found it: call its maker
        .map(|(_, make)| make())
}

/// A new random engine, seeded from the clock so that every run plays different moves.
fn random_engine() -> Box<dyn Engine> {
    Box::new(RandomEngine::new(clock_seed()))
}

/// A new Engine A (alpha-beta search, material evaluation).
fn ab_engine() -> Box<dyn Engine> {
    Box::new(AbEngine::new())
}

/// The nanoseconds since 1970, or 0 if the clock is set before that: a seed that differs from
/// run to run.
fn clock_seed() -> u64 {
    // clock before 1970 → 0, otherwise the nanoseconds cut to 64 bits
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64)
}

/// Prints what went wrong and how to run the binary, on stderr (stdout is for the UCI protocol
/// only), and gives exit code 2, the usual code for a wrong command line.
fn usage(problem: &str) -> ExitCode {
    let names: Vec<&str> = ENGINES.iter().map(|(name, _)| *name).collect();
    eprintln!("uci: {problem}");
    eprintln!(
        "usage: uci [ENGINE]   engines: {} (without a name: {DEFAULT_ENGINE})",
        names.join(", ")
    );
    ExitCode::from(2)
}
