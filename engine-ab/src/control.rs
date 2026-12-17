//! What can stop a search (the run flag, a time limit, a node limit), and the count of the
//! positions it has looked at.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// How many positions the search looks at between two looks at the clock: reading the clock
/// costs more than reading the run flag, which it reads at every position.
const NODES_PER_CLOCK_CHECK: u64 = 256;

/// What one search carries through all its calls: the positions counted so far, and what can
/// stop it (the run flag, the time limit as a moment on the clock, and the node limit).
pub(crate) struct SearchControl<'flag> {
    /// The positions searched so far, over all the depths of this search.
    nodes: u64,
    /// The engine's run flag: `false` means return now.
    run_flag: &'flag AtomicBool,
    /// The moment the search's time is over, or `None` without a time limit.
    deadline: Option<Instant>,
    /// The most positions the search may look at, or `None` without a node limit.
    node_limit: Option<u64>,
    /// Whether the search was told to stop. Once `true` it stays `true`, and every score the
    /// search returns from then on means nothing.
    stopped: bool,
}

impl<'flag> SearchControl<'flag> {
    /// The control of a search that starts now: no position counted yet, not stopped. It stops
    /// when `run_flag` is lowered, at `deadline` when there is one, or when `node_limit`
    /// positions were counted when there is one.
    pub(crate) fn new(
        run_flag: &'flag AtomicBool,
        deadline: Option<Instant>,
        node_limit: Option<u64>,
    ) -> Self {
        SearchControl {
            nodes: 0,
            run_flag,
            deadline,
            node_limit,
            stopped: false,
        }
    }

    /// Counts one more position searched.
    pub(crate) fn count_position(&mut self) {
        self.nodes += 1;
    }

    /// The positions searched so far, over all the depths of this search.
    pub(crate) fn nodes(&self) -> u64 {
        self.nodes
    }

    /// Whether the search was told to stop: every score it returns from then on means nothing.
    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Whether the run flag is down: someone told the search to return now.
    fn flag_is_down(&self) -> bool {
        !self.run_flag.load(Ordering::Relaxed)
    }

    /// Whether the search's time is over. Never, without a time limit. Reads the clock.
    fn time_is_over(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// Whether the node limit is used up: no position more may be counted. Never, without a node
    /// limit.
    fn nodes_are_used_up(&self) -> bool {
        self.node_limit.is_some_and(|limit| self.nodes >= limit)
    }

    /// Whether the search has to stop, asked between two depths: the run flag is down, the nodes
    /// are used up, or the time is over. Reads the clock every time, which is fine for a place
    /// reached this rarely.
    pub(crate) fn should_stop_between_depths(&mut self) -> bool {
        if self.flag_is_down() || self.nodes_are_used_up() || self.time_is_over() {
            self.stopped = true;
        }
        self.stopped
    }

    /// Whether the search has to stop, asked at every position before it is counted: the run
    /// flag and the node limit are looked at every time, the clock only once every
    /// `NODES_PER_CLOCK_CHECK` positions.
    pub(crate) fn should_stop_at_position(&mut self) -> bool {
        let clock_check_is_due = self.nodes.is_multiple_of(NODES_PER_CLOCK_CHECK);
        if self.flag_is_down()
            || self.nodes_are_used_up()
            || (clock_check_is_due && self.time_is_over())
        {
            self.stopped = true;
        }
        self.stopped
    }
}
