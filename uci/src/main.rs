//! The `uci` binary: the random engine, speaking UCI on stdin and stdout. Chess GUIs (Cute Chess)
//! and lichess-bot start it and talk to it through pipes.

use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

use engine_random::RandomEngine;

/// Answers UCI commands until `quit` or the end of the input. The random engine is seeded from
/// the clock, so every run plays different moves.
fn main() -> io::Result<()> {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    let mut engine = RandomEngine::new(seed);
    uci::run(io::stdin().lock(), &mut io::stdout().lock(), &mut engine)
}
