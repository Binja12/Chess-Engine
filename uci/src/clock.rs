//! The chess clock: the clock times a `go` gives (`wtime`, `btime`, `winc`, `binc`), and how long
//! the engine may think on a move with them.

use std::time::Duration;

use board::color::Color;

// the unit tests live in clock/tests.rs
#[cfg(test)]
mod tests;

/// Kept back from every move's time: what it costs to get the answer to the GUI.
pub(crate) const SAFETY_MARGIN: Duration = Duration::from_millis(50);

/// The clock times of a `go` command. `Clock::default()` is a `go` without any: no times, and
/// increments of zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Clock {
    /// The time left on White's clock (`wtime`), or `None` when the `go` gave none.
    pub(crate) white_time: Option<Duration>,
    /// The time left on Black's clock (`btime`), or `None` when the `go` gave none.
    pub(crate) black_time: Option<Duration>,
    /// What White's clock gets back after each move (`winc`): zero when the `go` gave none.
    pub(crate) white_increment: Duration,
    /// What Black's clock gets back after each move (`binc`): zero when the `go` gave none.
    pub(crate) black_increment: Duration,
}

impl Clock {
    /// How long `side` may think on its move (`clock_budget` of its time and increment), or
    /// `None` when the `go` gave no time for `side`.
    pub(crate) fn budget(&self, side: Color) -> Option<Duration> {
        let (remaining, increment) = match side {
            Color::White => (self.white_time?, self.white_increment),
            Color::Black => (self.black_time?, self.black_increment),
        };
        Some(clock_budget(remaining, increment))
    }
}

/// How long the engine may think on this move: a tenth of `remaining` (the time left on its
/// clock), less `increment` (what the clock gets back after each move, zero without one) and the
/// safety margin. So at least the increment is still on the clock after the move. Zero when
/// nothing is left over: there is no other rule for a low clock.
pub(crate) fn clock_budget(remaining: Duration, increment: Duration) -> Duration {
    // saturating_sub stops at zero instead of going negative (a Duration cannot be negative)
    (remaining / 10)
        .saturating_sub(increment)
        .saturating_sub(SAFETY_MARGIN)
}
