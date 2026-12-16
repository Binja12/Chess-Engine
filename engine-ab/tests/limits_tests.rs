//! # Search limits and stopping (CE-14, the engine part)
//!
//! **What is tested.** `AbEngine` through the `Engine` trait, asked for its best moves with every
//! kind of limit, and stopped through its run flag while it searches.
//! - the run flag is the caller's to write: a new engine's flag is up, so it searches without the
//!   caller touching the flag; a search leaves the flag as it found it, up after a search that
//!   ended by itself and down after one that the flag ended;
//! - a flag lowered before a search is obeyed: that search returns at once, whatever its limits,
//!   with the first legal moves in move generation order and one report, with depth 0; so does
//!   every search after it, until the caller raises the flag, and then the next search runs
//!   normally;
//! - lowering the flag while a search runs ends that search promptly;
//! - the reports: one per finished depth, the depths 1, 2, 3, ... in order, the nodes never going
//!   down, every line starting with a legal move, and the last report describing the answer;
//! - a depth limit: the last report names that depth;
//! - a time limit: the search returns when the time is over, no later than `LATE` after it, and
//!   in a position with plenty to search not before 90% of it;
//! - a depth and a time: the search ends at whichever comes first;
//! - neither a depth nor a time: the search goes on until the flag is lowered;
//! - no limits passed: the limits from `set_limits`, or the default of 1 second;
//! - more time never gives a shallower answer;
//! - a search ended by the flag or by the time answers with what its last report describes:
//!   as many different legal moves as asked for (or every legal move when there are fewer), the
//!   first one the first move of the last report's line;
//! - a time limit of zero answers with the first legal moves in move generation order, and
//!   reports once, with depth 0;
//! - no legal move (checkmate, stalemate): no moves and no report, whatever the limits;
//! - the answer does not depend on what ended the search: when the last report names depth D,
//!   the first move is the first move of a search limited to depth D only;
//! - a node limit: no report names more nodes than the limit, the search ends by itself without
//!   a depth, a time or a stop, and it answers with what its last report describes, like a search
//!   ended by the time or the flag;
//! - the same node limit in the same position gives the same answer and the same reports every
//!   time, and more nodes never give a shallower answer;
//! - a node limit too small to finish depth 1 (0 or 1) answers like a time of zero: the first
//!   legal moves in move generation order, and one report, with depth 0;
//! - a node limit next to a depth or a time: the search ends at whichever comes first; the run
//!   flag still ends a search that has nodes left;
//! - no node limit searches like a node limit that is never reached.
//!
//! **The positions.** The start position, Kiwipete (a busy middlegame), a rook endgame, a
//! position with a single legal move and a position in check; fool's mate and a stalemate for
//! the positions without a legal move. Each is checked with the board crate's rules, so a failure
//! points at the engine, not at the position.
//!
//! **Timing.** These tests measure real time, around the engine call itself. So that one search
//! does not slow another down, the searches of this file run one at a time. Every search runs on
//! its own thread and is waited for at most `HANG`: a search that never returns fails its test
//! instead of hanging it.
//!
//! Run only these tests with `cargo test -p engine-ab --test limits_tests`.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use board::movegen::legal_moves;
use board::moves::Move;
use board::position::{Position, START_FEN};
use engine_ab::AbEngine;
use engine_api::{DEFAULT_TIME, Engine, SearchInfo, SearchLimits};

/// How long a search is waited for before its test fails: far longer than any search here takes.
const HANG: Duration = Duration::from_secs(10);

/// How much after its time limit a search may return (the Jira margin: 1000 ms within 1.1 s).
const LATE: Duration = Duration::from_millis(100);

/// How long after the run flag was lowered a search may take to return.
const STOPS_WITHIN: Duration = Duration::from_secs(1);

/// How long a search that finds its run flag down may take to return.
const AT_ONCE: Duration = Duration::from_millis(100);

/// How long a test lets a search run before it lowers the run flag from outside.
const BEFORE_STOP: Duration = Duration::from_millis(100);

/// A depth no search here reaches before its time is over or it is stopped.
const OUT_OF_REACH: u32 = 30;

/// A node limit no search here reaches before its depth is done, its time is over or it is
/// stopped.
const NODES_OUT_OF_REACH: u64 = 1_000_000_000_000;

/// How long a search that only a small node limit ends may take: far longer than it needs, and
/// well inside `HANG`.
const ENDS_WITHIN: Duration = Duration::from_secs(5);

/// Kiwipete (perft position 2): a busy middlegame position, 48 legal moves.
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

/// Perft position 3: a rook endgame with few pieces, 14 legal moves.
const ENDGAME: &str = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";

/// Black has a single legal move, h8h7: the g1 rook covers the whole g-file.
const ONE_LEGAL_MOVE: &str = "7k/8/5K2/8/8/8/8/6R1 b - - 0 1";

/// White is in check from the e7 rook, and can block with the bishop or the knight, or step aside.
const IN_CHECK: &str = "4k3/4r3/8/8/8/2N5/3P1P2/R3KB2 w - - 0 1";

/// Fool's mate: after 1. f3 e5 2. g4 Qh4# White is checkmated.
const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

/// Stalemate: Black's king is not in check, but the f7 queen and the g6 king cover every square
/// next to it.
const STALEMATE: &str = "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1";

/// Lets one search of this file run at a time, so that the times measured are each search's own.
static ONE_SEARCH_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Parses a FEN that the test knows is valid.
fn parse(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|e| panic!("{fen:?} should parse, got {e:?}"))
}

/// The legal moves of `pos`, in move generation order, from the board crate (checked by perft and
/// the oracle in CE-8).
fn legal(pos: &Position) -> Vec<Move> {
    legal_moves(&mut pos.clone()).as_slice().to_vec()
}

/// The moves as UCI text (e.g. `e2e4`), for comparing and for failure messages.
fn texts(moves: &[Move]) -> Vec<String> {
    moves.iter().map(|mv| mv.to_string()).collect()
}

/// The position reached by playing the moves with these UCI texts from the start position.
fn play(moves: &[&str]) -> Position {
    let mut pos = parse(START_FEN);
    for text in moves {
        let mv = legal(&pos)
            .into_iter()
            .find(|mv| mv.to_string() == *text)
            .unwrap_or_else(|| panic!("{text} is not a legal move in {}", pos.to_fen()));
        pos.make_move(mv);
    }
    pos
}

/// Limits with this depth and this time (in milliseconds), and no node limit.
fn limits(depth: Option<u32>, time_ms: Option<u64>) -> SearchLimits {
    SearchLimits {
        depth,
        nodes: None,
        time: time_ms.map(Duration::from_millis),
    }
}

/// Limits that search to `depth` half-moves and nothing else.
fn depth_only(depth: u32) -> SearchLimits {
    limits(Some(depth), None)
}

/// Limits that search for `ms` milliseconds and nothing else.
fn time_only(ms: u64) -> SearchLimits {
    limits(None, Some(ms))
}

/// No limit of any kind: only the run flag ends such a search.
fn no_limit() -> SearchLimits {
    limits(None, None)
}

/// Limits with this depth, this node limit and this time (in milliseconds).
fn with_nodes(depth: Option<u32>, nodes: u64, time_ms: Option<u64>) -> SearchLimits {
    SearchLimits {
        nodes: Some(nodes),
        ..limits(depth, time_ms)
    }
}

/// Limits that search at most `nodes` positions and nothing else.
fn nodes_only(nodes: u64) -> SearchLimits {
    with_nodes(None, nodes, None)
}

/// The two positions with plenty to search, each with its name: the start position and Kiwipete.
/// Checks each with the board crate's rules before giving it.
fn busy_positions() -> Vec<(&'static str, Position)> {
    let start = parse(START_FEN);
    assert_eq!(legal(&start).len(), 20, "the test's own check: start");
    let kiwipete = parse(KIWIPETE);
    assert_eq!(legal(&kiwipete).len(), 48, "the test's own check: Kiwipete");
    vec![("start", start), ("Kiwipete", kiwipete)]
}

/// Five kinds of position with a legal move, each with its name: the two busy ones, a rook
/// endgame, a single legal move, and a position in check. Checks each with the board crate's
/// rules before giving it.
fn positions() -> Vec<(&'static str, Position)> {
    let mut all = busy_positions();
    let endgame = parse(ENDGAME);
    assert_eq!(legal(&endgame).len(), 14, "the test's own check: {ENDGAME}");
    let single = parse(ONE_LEGAL_MOVE);
    assert_eq!(
        texts(&legal(&single)),
        ["h8h7"],
        "the test's own check: {ONE_LEGAL_MOVE}"
    );
    let checked = parse(IN_CHECK);
    assert!(
        checked.in_check() && !legal(&checked).is_empty(),
        "the test's own check: {IN_CHECK}"
    );
    all.push(("endgame", endgame));
    all.push(("one legal move", single));
    all.push(("in check", checked));
    all
}

/// The two positions without a legal move, each with its name: a checkmate and a stalemate.
/// Checks each with the board crate's rules before giving it.
fn positions_without_a_move() -> Vec<(&'static str, Position)> {
    let mut mated = play(&FOOLS_MATE);
    assert!(mated.is_checkmate(), "the test's own check: fool's mate");
    let mut stalemate = parse(STALEMATE);
    assert!(
        stalemate.is_stalemate(),
        "the test's own check: {STALEMATE}"
    );
    vec![("fool's mate", mated), ("stalemate", stalemate)]
}

/// What a guarded engine call gave back.
struct Guarded<T> {
    /// What the call returned.
    result: T,
    /// How long the call took, measured right around it.
    elapsed: Duration,
    /// How long after the test lowered the run flag from outside the call returned; `None` when
    /// the test did not lower it from outside.
    after_stop: Option<Duration>,
    /// The engine, for the next call.
    engine: AbEngine,
}

/// Runs `call` with the engine on its own thread and waits for it, at most `HANG`: a call that
/// does not return fails the test (the run flag is lowered first, so that the thread can end).
/// With `lower_after`, waits that long, fails if the call has returned already, and lowers the
/// run flag. `context` names the call in the failure messages.
fn guarded<T: Send + 'static>(
    mut engine: AbEngine,
    lower_after: Option<Duration>,
    context: &str,
    call: impl FnOnce(&mut AbEngine) -> T + Send + 'static,
) -> Guarded<T> {
    // a failed test leaves the lock poisoned: the others still take their turn
    let _turn = ONE_SEARCH_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let run_flag = engine.run_flag();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let started = Instant::now();
        let result = call(&mut engine);
        let ended = Instant::now();
        // the test may have given up waiting: nothing to do then
        let _ = sender.send((result, started, ended, engine));
    });
    let mut lowered = None;
    if let Some(wait) = lower_after {
        thread::sleep(wait);
        assert!(
            receiver.try_recv().is_err(),
            "{context}: the search returned within {wait:?}, before the run flag was lowered"
        );
        lowered = Some(Instant::now());
        run_flag.store(false, Ordering::Relaxed);
    }
    match receiver.recv_timeout(HANG) {
        Ok((result, started, ended, engine)) => Guarded {
            result,
            elapsed: ended.duration_since(started),
            after_stop: lowered.map(|lowered| ended.saturating_duration_since(lowered)),
            engine,
        },
        Err(RecvTimeoutError::Timeout) => {
            run_flag.store(false, Ordering::Relaxed);
            panic!("{context}: the search did not return within {HANG:?}")
        }
        Err(RecvTimeoutError::Disconnected) => panic!("{context}: the search panicked"),
    }
}

/// What a test does to the run flag while a search runs.
#[derive(Clone, Copy, Debug)]
enum Stop {
    /// Nothing: the search ends by its own limits.
    Never,
    /// Lowers the flag from the test's thread, this long after the search was started.
    After(Duration),
    /// Lowers the flag from inside the report of this depth.
    AtReport(u32),
}

/// One search through `get_moves_with_info`, and everything a test looks at afterwards.
struct Search {
    /// The moves the engine answered with.
    answer: Vec<Move>,
    /// Every report, in the order they came.
    reports: Vec<SearchInfo>,
    /// The run flag as each report found it.
    flag_at_reports: Vec<bool>,
    /// The run flag as the search left it.
    flag_after: bool,
    /// How long the call took.
    elapsed: Duration,
    /// How long after the run flag was lowered the call returned; `None` when the test did not
    /// lower it while the search ran.
    after_stop: Option<Duration>,
    /// The engine, for the next search.
    engine: AbEngine,
    /// The position, how many moves were asked for, the limits and the stop, for failure messages.
    context: String,
}

impl Search {
    /// The depth of the last report. Panics when there was no report.
    fn last_depth(&self) -> u32 {
        self.reports
            .last()
            .unwrap_or_else(|| panic!("{}: no report", self.context))
            .depth
    }

    /// The first move of the answer, as UCI text. Panics when the answer is empty.
    fn first_move(&self) -> String {
        self.answer
            .first()
            .unwrap_or_else(|| panic!("{}: no moves returned", self.context))
            .to_string()
    }
}

/// Asks `engine` for its `n` best moves in `pos` with `get_moves_with_info`, guarded against a
/// search that does not return, and doing `stop` to the run flag meanwhile. The search finds the
/// run flag as the engine came: this function writes it only as `stop` says.
fn search(
    engine: AbEngine,
    pos: &Position,
    n: usize,
    limits: Option<SearchLimits>,
    stop: Stop,
) -> Search {
    let context = format!("{limits:?}, {n} asked, {stop:?}, in {}", pos.to_fen());
    let run_flag = engine.run_flag();
    // when the report that lowers the flag did so
    let lowered_at: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let lowered_in_report = Arc::clone(&lowered_at);
    let lower_after = match stop {
        Stop::After(wait) => Some(wait),
        _ => None,
    };
    let searched = pos.clone();
    let done = guarded(engine, lower_after, &context, move |engine| {
        let mut reports = Vec::new();
        let mut flag_at_reports = Vec::new();
        let answer = engine.get_moves_with_info(&searched, n, limits, &mut |info: &SearchInfo| {
            reports.push(info.clone());
            flag_at_reports.push(run_flag.load(Ordering::Relaxed));
            if let Stop::AtReport(depth) = stop {
                let mut lowered = lowered_in_report.lock().expect("nobody panics with it");
                if info.depth >= depth && lowered.is_none() {
                    *lowered = Some(Instant::now());
                    run_flag.store(false, Ordering::Relaxed);
                }
            }
        });
        (answer, reports, flag_at_reports, Instant::now())
    });
    let (answer, reports, flag_at_reports, ended) = done.result;
    let in_report = lowered_at.lock().expect("nobody panics with it").take();
    Search {
        answer,
        reports,
        flag_at_reports,
        flag_after: done.engine.run_flag().load(Ordering::Relaxed),
        elapsed: done.elapsed,
        after_stop: done
            .after_stop
            .or(in_report.map(|lowered| ended.saturating_duration_since(lowered))),
        engine: done.engine,
        context,
    }
}

/// Panics unless the search answered and reported as a search of `pos` for `n` moves must,
/// however it ended:
/// - no legal move: no moves and no report;
/// - otherwise at least one report, and as many different legal moves as asked for (every legal
///   move when there are fewer), the first one the first move of the last report's line;
/// - a first report with depth 0 is the only one, and the answer is then the first legal moves in
///   move generation order;
/// - otherwise the reported depths are 1, 2, 3, ..., the nodes never go down, and every line
///   starts with a legal move.
///
/// Returns the depth of the last report (0 when there was none).
fn assert_answers_as_reported(search: &Search, pos: &Position, n: usize) -> u32 {
    let context = &search.context;
    let allowed = legal(pos);
    let answer = texts(&search.answer);
    if allowed.is_empty() {
        assert!(
            search.answer.is_empty(),
            "{context}: {answer:?} in a position without a legal move"
        );
        assert!(
            search.reports.is_empty(),
            "{context}: reported {:?} in a position without a legal move",
            search.reports
        );
        return 0;
    }
    let depths: Vec<u32> = search.reports.iter().map(|info| info.depth).collect();
    assert!(!depths.is_empty(), "{context}: no report");

    let different: HashSet<Move> = search.answer.iter().copied().collect();
    assert_eq!(
        search.answer.len(),
        n.min(allowed.len()),
        "{context}: {answer:?} is not the number of moves asked for"
    );
    assert!(
        different.len() == search.answer.len()
            && search.answer.iter().all(|mv| allowed.contains(mv)),
        "{context}: {answer:?} are not different legal moves"
    );

    for info in &search.reports {
        assert!(
            info.pv.first().is_some_and(|mv| allowed.contains(mv)),
            "{context}: the line {:?} of the report of depth {} does not start with a legal move",
            texts(&info.pv),
            info.depth
        );
    }
    let last = search.reports.last().expect("there is a report");
    assert_eq!(
        last.pv.first().map(|mv| mv.to_string()),
        answer.first().cloned(),
        "{context}: the last report's line {:?} against the answer {answer:?}",
        texts(&last.pv)
    );

    if depths[0] == 0 {
        assert_eq!(depths, [0], "{context}: the reported depths");
        assert_eq!(
            answer,
            texts(&allowed[..n.min(allowed.len())]),
            "{context}: the answer after a report of depth 0 (left) against the first legal \
             moves (right)"
        );
        return 0;
    }
    let in_order: Vec<u32> = (1..=depths.len() as u32).collect();
    assert_eq!(depths, in_order, "{context}: the reported depths");
    let nodes: Vec<u64> = search.reports.iter().map(|info| info.nodes).collect();
    assert!(
        nodes.windows(2).all(|pair| pair[0] <= pair[1]),
        "{context}: the reported nodes go down: {nodes:?}"
    );
    last.depth
}

/// Panics unless the search returned no later than `LATE` after `time`.
fn assert_not_late(search: &Search, time: Duration) {
    assert!(
        search.elapsed <= time + LATE,
        "{}: returned after {:?}, more than {LATE:?} after its time of {time:?}",
        search.context,
        search.elapsed
    );
}

/// Panics unless the search used at least 90% of `time`.
fn assert_not_early(search: &Search, time: Duration) {
    assert!(
        search.elapsed * 10 >= time * 9,
        "{}: returned after {:?}, before 90% of its time of {time:?}",
        search.context,
        search.elapsed
    );
}

/// Panics unless the search returned within `STOPS_WITHIN` of the run flag being lowered.
fn assert_stopped_promptly(search: &Search) {
    let after_stop = search
        .after_stop
        .unwrap_or_else(|| panic!("{}: the run flag was never lowered", search.context));
    assert!(
        after_stop <= STOPS_WITHIN,
        "{}: returned {after_stop:?} after the run flag was lowered",
        search.context
    );
}

/// A new engine whose run flag the caller has lowered.
fn engine_with_its_flag_down() -> AbEngine {
    let engine = AbEngine::new();
    engine.run_flag().store(false, Ordering::Relaxed);
    engine
}

/// Panics unless the search of `pos` for `n` moves answered as a search that finds its run flag
/// down must: within `AT_ONCE`, with the first legal moves in move generation order and one
/// report, with depth 0 (no moves and no report without a legal move), the run flag still down
/// afterwards.
fn assert_returned_at_once(search: &Search, pos: &Position, n: usize) {
    let context = &search.context;
    assert!(
        search.elapsed <= AT_ONCE,
        "{context}: with the run flag down, returned after {:?}",
        search.elapsed
    );
    let last = assert_answers_as_reported(search, pos, n);
    assert_eq!(
        last, 0,
        "{context}: the last reported depth of a search that found the run flag down"
    );
    assert!(
        !search.flag_after,
        "{context}: the run flag is up after a search that found it down"
    );
}

/// Panics unless every report of the search names at most `n_nodes` nodes.
fn assert_within_its_nodes(search: &Search, n_nodes: u64) {
    let nodes: Vec<u64> = search.reports.iter().map(|info| info.nodes).collect();
    assert!(
        nodes.iter().all(|&count| count <= n_nodes),
        "{}: the reported nodes {nodes:?} pass the limit of {n_nodes}",
        search.context
    );
}

/// What the search reported, without the scores: the depth, the nodes and the line (as UCI text)
/// of every report, in order.
fn reported(search: &Search) -> Vec<(u32, u64, Vec<String>)> {
    search
        .reports
        .iter()
        .map(|info| (info.depth, info.nodes, texts(&info.pv)))
        .collect()
}

/// The first move a new engine answers with in `pos` when the only limit is the depth `d`.
fn first_move_at_depth(pos: &Position, d: u32) -> String {
    let reference = search(AbEngine::new(), pos, 1, Some(depth_only(d)), Stop::Never);
    assert_eq!(
        reference.last_depth(),
        d,
        "{}: the last reported depth",
        reference.context
    );
    reference.first_move()
}

/// Panics unless the search's first move is the first move of a search of `pos` limited only to
/// the depth of its last report, which must be at least 1.
fn assert_same_first_move_as_its_depth(search: &Search, pos: &Position) {
    let reached = search.last_depth();
    assert!(reached >= 1, "{}: no depth was finished", search.context);
    assert_eq!(
        search.first_move(),
        first_move_at_depth(pos, reached),
        "{}: the first move (left) against the first move of a search to depth {reached} only \
         (right)",
        search.context
    );
}

// 1. a new engine is ready to search: its run flag is up, from `new` and from `default`, and it
//    searches without the caller touching the flag. Every report finds the flag up, it is still
//    up afterwards, and the answer is the one of an engine whose flag the caller raised first
#[test]
fn a_new_engine_is_ready_to_search() {
    assert!(
        AbEngine::new().run_flag().load(Ordering::Relaxed),
        "the run flag of a new engine is down"
    );
    assert!(
        AbEngine::default().run_flag().load(Ordering::Relaxed),
        "the run flag of a default engine is down"
    );
    for (name, pos) in positions() {
        let untouched = search(AbEngine::new(), &pos, 3, Some(depth_only(3)), Stop::Never);
        assert_answers_as_reported(&untouched, &pos, 3);
        assert_eq!(untouched.last_depth(), 3, "{name}: the last reported depth");
        assert!(
            untouched.flag_at_reports.iter().all(|&up| up),
            "{name}: the run flag at each report: {:?}",
            untouched.flag_at_reports
        );
        assert!(
            untouched.flag_after,
            "{name}: the run flag is down after the search"
        );

        let raised_first = AbEngine::new();
        raised_first.run_flag().store(true, Ordering::Relaxed);
        let raised = search(raised_first, &pos, 3, Some(depth_only(3)), Stop::Never);
        assert_eq!(
            texts(&untouched.answer),
            texts(&raised.answer),
            "{name}: flag untouched (left) against flag raised by the caller (right)"
        );
    }
}

// 2. a run flag the caller lowered before the search is obeyed: the search returns within 100 ms
//    whatever its limits (none, a depth out of reach, a long time, nodes out of reach), with the
//    first legal moves in move generation order, as many as asked for, and one report, with
//    depth 0; without a legal move, with no moves and no report. The flag is still down afterwards
#[test]
fn a_flag_lowered_before_the_search_is_obeyed() {
    let all_limits = [
        no_limit(),
        depth_only(OUT_OF_REACH),
        time_only(5000),
        nodes_only(NODES_OUT_OF_REACH),
    ];
    for (_, pos) in positions() {
        let more_than_legal = legal(&pos).len() + 1;
        for limits in all_limits {
            for n in [1, 3, more_than_legal] {
                let found = search(
                    engine_with_its_flag_down(),
                    &pos,
                    n,
                    Some(limits),
                    Stop::Never,
                );
                assert_returned_at_once(&found, &pos, n);
            }
        }
    }
    for (_, pos) in positions_without_a_move() {
        for limits in all_limits {
            let found = search(
                engine_with_its_flag_down(),
                &pos,
                1,
                Some(limits),
                Stop::Never,
            );
            assert_returned_at_once(&found, &pos, 1);
        }
    }
}

// 3. with a depth limit the reports come once per depth, 1, 2, ... up to that depth, the nodes
//    never go down, every line starts with a legal move, and the last report describes the answer
#[test]
fn a_depth_limit_reports_every_depth_up_to_it_in_order() {
    for (name, pos) in positions() {
        let more_than_legal = legal(&pos).len() + 1;
        for d in 1..=3 {
            for n in [1, more_than_legal] {
                let found = search(AbEngine::new(), &pos, n, Some(depth_only(d)), Stop::Never);
                let last = assert_answers_as_reported(&found, &pos, n);
                assert_eq!(
                    last, d,
                    "{name}, depth {d}, {n} asked: the last reported depth"
                );
                assert_eq!(
                    found.reports.len(),
                    d as usize,
                    "{name}, depth {d}, {n} asked: the number of reports"
                );
            }
        }
    }
}

// 4. with a time limit the reports come once per depth too, 1, 2, 3, ... in order, with nodes
//    that never go down and lines that start with a legal move; at least depth 1 is finished
#[test]
fn a_time_limit_reports_every_finished_depth_in_order() {
    for (name, pos) in positions() {
        let found = search(AbEngine::new(), &pos, 1, Some(time_only(200)), Stop::Never);
        let last = assert_answers_as_reported(&found, &pos, 1);
        assert!(last >= 1, "{name}: no depth was finished in 200 ms");
    }
}

// 5. a time limit ends the search: it returns no later than 100 ms after its time, in every kind
//    of position and for a short and a longer time
#[test]
fn a_time_limit_is_not_overrun() {
    for (_, pos) in positions() {
        for ms in [50, 200] {
            let found = search(AbEngine::new(), &pos, 1, Some(time_only(ms)), Stop::Never);
            assert_answers_as_reported(&found, &pos, 1);
            assert_not_late(&found, Duration::from_millis(ms));
        }
    }
}

// 6. a time limit is used: in a position with plenty to search, the search does not return
//    before 90% of its time
#[test]
fn a_time_limit_is_used_where_there_is_plenty_to_search() {
    for (_, pos) in busy_positions() {
        for ms in [50, 300] {
            let found = search(AbEngine::new(), &pos, 1, Some(time_only(ms)), Stop::Never);
            assert_not_early(&found, Duration::from_millis(ms));
            assert_not_late(&found, Duration::from_millis(ms));
        }
    }
}

// 7. a depth and a time, the depth done first: the search returns long before the time is over,
//    and its last report names the depth
#[test]
fn a_finished_depth_ends_the_search_before_its_time() {
    for (name, pos) in positions() {
        let found = search(
            AbEngine::new(),
            &pos,
            1,
            Some(limits(Some(2), Some(5000))),
            Stop::Never,
        );
        let last = assert_answers_as_reported(&found, &pos, 1);
        assert_eq!(last, 2, "{name}: the last reported depth");
        assert!(
            found.elapsed < Duration::from_secs(2),
            "{name}: depth 2 with 5 s returned after {:?}",
            found.elapsed
        );
    }
}

// 8. a depth and a time, the time over first: the search returns within 100 ms of the time, with
//    a last report below the depth; where there is plenty to search, not before 90% of the time
#[test]
fn the_time_ends_the_search_before_its_depth() {
    let time = Duration::from_millis(200);
    for (name, pos) in positions() {
        let found = search(
            AbEngine::new(),
            &pos,
            1,
            Some(limits(Some(OUT_OF_REACH), Some(200))),
            Stop::Never,
        );
        let last = assert_answers_as_reported(&found, &pos, 1);
        assert_not_late(&found, time);
        assert!(
            last < OUT_OF_REACH,
            "the test's own check: {name} reached depth {OUT_OF_REACH} in {time:?}"
        );
    }
    for (_, pos) in busy_positions() {
        let found = search(
            AbEngine::new(),
            &pos,
            1,
            Some(limits(Some(OUT_OF_REACH), Some(200))),
            Stop::Never,
        );
        assert_not_early(&found, time);
    }
}

// 9. neither a depth nor a time: the search is still running after a while, and ends promptly
//    once the run flag is lowered, with an answer its last report describes, in every kind of
//    position and for 1 move, 3 moves and more moves than the position has
#[test]
fn a_search_without_limits_runs_until_the_flag_is_lowered() {
    for (name, pos) in positions() {
        let more_than_legal = legal(&pos).len() + 1;
        for n in [1, 3, more_than_legal] {
            let stopped = search(
                AbEngine::new(),
                &pos,
                n,
                Some(no_limit()),
                Stop::After(BEFORE_STOP),
            );
            assert_stopped_promptly(&stopped);
            let last = assert_answers_as_reported(&stopped, &pos, n);
            assert!(last >= 1, "{name}, {n} asked: no depth was finished");
        }
    }
}

// 10. lowering the run flag ends a search promptly whatever limits it has left: a depth out of
//     reach, a long time, or both
#[test]
fn lowering_the_flag_ends_a_search_that_has_depth_or_time_left() {
    let unreached = [
        limits(Some(OUT_OF_REACH), None),
        limits(None, Some(5000)),
        limits(Some(OUT_OF_REACH), Some(5000)),
    ];
    for (name, pos) in busy_positions() {
        for limits in unreached {
            let stopped = search(
                AbEngine::new(),
                &pos,
                3,
                Some(limits),
                Stop::After(BEFORE_STOP),
            );
            assert_stopped_promptly(&stopped);
            let last = assert_answers_as_reported(&stopped, &pos, 3);
            assert!(
                (1..OUT_OF_REACH).contains(&last),
                "{name}, {limits:?}: the last reported depth is {last}"
            );
        }
    }
}

// 11. lowering the run flag from inside a report ends the search promptly too, with an answer
//     its last report describes, the report of the depth it was lowered at or a later one
#[test]
fn lowering_the_flag_from_a_report_ends_the_search() {
    for (name, pos) in positions() {
        for at in [1, 2] {
            for limits in [no_limit(), depth_only(OUT_OF_REACH)] {
                let stopped = search(AbEngine::new(), &pos, 3, Some(limits), Stop::AtReport(at));
                assert_stopped_promptly(&stopped);
                let last = assert_answers_as_reported(&stopped, &pos, 3);
                assert!(
                    (at..OUT_OF_REACH).contains(&last),
                    "{name}, {limits:?}, lowered at the report of depth {at}: the last reported \
                     depth is {last}"
                );
            }
        }
    }
}

// 12. after a search that the run flag ended, the flag stays down until the caller raises it:
//     the next search on the same engine returns at once, and once the caller has raised the
//     flag the search after that finishes its depth and answers like a new engine. The same
//     whether the flag was lowered from outside or from inside a report
#[test]
fn a_stopped_engine_searches_again_once_the_caller_raises_the_flag() {
    for (name, pos) in positions() {
        for stop in [Stop::After(BEFORE_STOP), Stop::AtReport(1)] {
            let stopped = search(AbEngine::new(), &pos, 1, Some(no_limit()), stop);
            assert_stopped_promptly(&stopped);

            let still_stopped = search(stopped.engine, &pos, 3, Some(depth_only(3)), Stop::Never);
            assert_returned_at_once(&still_stopped, &pos, 3);

            still_stopped
                .engine
                .run_flag()
                .store(true, Ordering::Relaxed);
            let again = search(
                still_stopped.engine,
                &pos,
                3,
                Some(depth_only(3)),
                Stop::Never,
            );
            let last = assert_answers_as_reported(&again, &pos, 3);
            assert_eq!(
                last, 3,
                "{name}, {stop:?}: the last reported depth once the flag was raised again"
            );
            let fresh = search(AbEngine::new(), &pos, 3, Some(depth_only(3)), Stop::Never);
            assert_eq!(
                texts(&again.answer),
                texts(&fresh.answer),
                "{name}, {stop:?}: after a stopped search (left) against a new engine (right)"
            );
        }
    }
}

// 13. no limits passed, and none set: the search takes the default of 1 second, not less than
//     90% of it and not more than 100 ms over it
#[test]
fn without_limits_a_new_engine_searches_for_the_default_second() {
    assert_eq!(
        SearchLimits::default().time,
        Some(DEFAULT_TIME),
        "the test's own check: the default limits"
    );
    let pos = parse(START_FEN);
    let found = search(AbEngine::new(), &pos, 1, None, Stop::Never);
    let last = assert_answers_as_reported(&found, &pos, 1);
    assert!(last >= 1, "no depth was finished in {DEFAULT_TIME:?}");
    assert_not_early(&found, DEFAULT_TIME);
    assert_not_late(&found, DEFAULT_TIME);
}

// 14. no limits passed, after `set_limits` with a time: the search takes that time. Limits
//     passed to one search are for that search only: the next one without limits takes the time
//     from `set_limits` again
#[test]
fn without_limits_the_time_from_set_limits_is_used() {
    let time = Duration::from_millis(150);
    for (name, pos) in busy_positions() {
        let mut engine = AbEngine::new();
        engine.set_limits(time_only(150));
        let set = search(engine, &pos, 1, None, Stop::Never);
        assert_answers_as_reported(&set, &pos, 1);
        assert_not_early(&set, time);
        assert_not_late(&set, time);

        let passed = search(set.engine, &pos, 1, Some(depth_only(1)), Stop::Never);
        assert_eq!(
            passed.last_depth(),
            1,
            "{name}: the last reported depth with depth 1 passed"
        );
        assert!(
            passed.elapsed * 10 < time * 9,
            "{name}: depth 1 passed, returned after {:?}",
            passed.elapsed
        );

        let set_again = search(passed.engine, &pos, 1, None, Stop::Never);
        assert_not_early(&set_again, time);
        assert_not_late(&set_again, time);
    }
}

// 15. more time never gives a shallower answer: the last reported depth with 400 ms is at least
//     the one with 50 ms, in the same position
#[test]
fn more_time_is_never_shallower() {
    for (name, pos) in positions().into_iter().take(3) {
        let short = search(AbEngine::new(), &pos, 1, Some(time_only(50)), Stop::Never);
        let long = search(AbEngine::new(), &pos, 1, Some(time_only(400)), Stop::Never);
        let shallow = assert_answers_as_reported(&short, &pos, 1);
        let deep = assert_answers_as_reported(&long, &pos, 1);
        assert!(
            deep >= shallow,
            "{name}: depth {deep} with 400 ms, depth {shallow} with 50 ms"
        );
    }
}

// 16. a search that its time ended answers with what its last report describes: as many
//     different legal moves as asked for (every legal move when there are fewer), the first one
//     the first move of the last report's line
#[test]
fn a_search_ended_by_its_time_answers_as_its_last_report_says() {
    for (name, pos) in positions() {
        let more_than_legal = legal(&pos).len() + 1;
        for n in [1, 3, more_than_legal] {
            let found = search(AbEngine::new(), &pos, n, Some(time_only(100)), Stop::Never);
            let last = assert_answers_as_reported(&found, &pos, n);
            assert!(
                last >= 1,
                "{name}, {n} asked: no depth was finished in 100 ms"
            );
            assert_not_late(&found, Duration::from_millis(100));
        }
    }
}

// 17. a time of zero: the answer is the first legal moves in move generation order, as many as
//     asked for, at once; there is one report, with depth 0 and a line that starts with the
//     answer's first move. The same with a depth next to the zero time
#[test]
fn a_time_of_zero_answers_with_the_first_legal_moves() {
    for (name, pos) in positions() {
        let allowed = legal(&pos);
        for n in [1, 3, allowed.len() + 1] {
            let expected = texts(&allowed[..n.min(allowed.len())]);
            for limits in [time_only(0), limits(Some(5), Some(0))] {
                let found = search(AbEngine::new(), &pos, n, Some(limits), Stop::Never);
                assert_eq!(
                    texts(&found.answer),
                    expected,
                    "{name}, {limits:?}, {n} asked: the answer (left) against the first legal \
                     moves (right)"
                );
                let depths: Vec<u32> = found.reports.iter().map(|info| info.depth).collect();
                assert_eq!(
                    depths,
                    [0],
                    "{name}, {limits:?}, {n} asked: the reported depths"
                );
                assert_eq!(
                    found.reports[0].pv.first().map(|mv| mv.to_string()),
                    expected.first().cloned(),
                    "{name}, {limits:?}, {n} asked: the line {:?}",
                    texts(&found.reports[0].pv)
                );
                assert_not_late(&found, Duration::ZERO);
            }
        }
    }
}

// 18. a time of zero through `get_moves`: the same first legal moves, without reports
#[test]
fn a_time_of_zero_answers_with_the_first_legal_moves_through_get_moves() {
    for (name, pos) in positions() {
        let allowed = legal(&pos);
        for n in [1, 3, allowed.len() + 1] {
            let searched = pos.clone();
            let context = format!("get_moves, zero time, {n} asked, in {}", pos.to_fen());
            let done = guarded(AbEngine::new(), None, &context, move |engine| {
                engine.get_moves(&searched, n, Some(time_only(0)))
            });
            assert_eq!(
                texts(&done.result),
                texts(&allowed[..n.min(allowed.len())]),
                "{name}, {n} asked: get_moves (left) against the first legal moves (right)"
            );
            assert!(
                done.elapsed <= LATE,
                "{name}, {n} asked: returned after {:?}",
                done.elapsed
            );
        }
    }
}

// 19. after a search with a time of zero, the same engine searches normally again
#[test]
fn a_search_after_a_time_of_zero_runs_again() {
    for (name, pos) in positions() {
        let zero = search(AbEngine::new(), &pos, 1, Some(time_only(0)), Stop::Never);
        let again = search(zero.engine, &pos, 1, Some(depth_only(2)), Stop::Never);
        let last = assert_answers_as_reported(&again, &pos, 1);
        assert_eq!(
            last, 2,
            "{name}: the last reported depth after a time of zero"
        );
    }
}

// 20. no legal move, nothing to answer: at checkmate and at stalemate the engine returns no moves
//     and reports nothing, whatever the limits, also without any limit and nobody lowering the
//     run flag
#[test]
fn no_moves_and_no_report_without_a_legal_move_whatever_the_limits() {
    let all_limits = [
        time_only(0),
        time_only(100),
        limits(Some(3), Some(100)),
        no_limit(),
    ];
    for (name, pos) in positions_without_a_move() {
        for limits in all_limits {
            for n in [1, 5] {
                let found = search(AbEngine::new(), &pos, n, Some(limits), Stop::Never);
                assert!(
                    found.answer.is_empty(),
                    "{name}, {limits:?}, {n} asked: {:?}",
                    texts(&found.answer)
                );
                assert!(
                    found.reports.is_empty(),
                    "{name}, {limits:?}, {n} asked: reported {:?}",
                    found.reports
                );
                assert_not_late(&found, limits.time.unwrap_or(Duration::ZERO));
            }
        }
    }
}

// 21. the answer does not depend on the time: a search that its time ended, with a last report
//     of depth D, starts its answer with the same move as a search to depth D only
#[test]
fn a_search_ended_by_its_time_answers_like_a_search_to_the_depth_it_reached() {
    for (_, pos) in positions() {
        let timed = search(AbEngine::new(), &pos, 1, Some(time_only(150)), Stop::Never);
        assert_answers_as_reported(&timed, &pos, 1);
        assert_same_first_move_as_its_depth(&timed, &pos);
    }
}

// 22. the answer does not depend on the stop: a search that the run flag ended, from outside or
//     from inside a report, with a last report of depth D, starts its answer with the same move
//     as a search to depth D only
#[test]
fn a_stopped_search_answers_like_a_search_to_the_depth_it_reached() {
    for (_, pos) in positions() {
        for stop in [Stop::After(BEFORE_STOP), Stop::AtReport(2)] {
            let stopped = search(AbEngine::new(), &pos, 1, Some(no_limit()), stop);
            assert_stopped_promptly(&stopped);
            assert_answers_as_reported(&stopped, &pos, 1);
            assert_same_first_move_as_its_depth(&stopped, &pos);
        }
    }
}

// 23. a node limit is never passed: with a limit of N positions every report names at most N
//     nodes, for a small, a medium and a large N, in every kind of position
#[test]
fn a_node_limit_is_never_passed() {
    for (_, pos) in positions() {
        for n_nodes in [50, 1_000, 20_000] {
            let found = search(
                AbEngine::new(),
                &pos,
                1,
                Some(nodes_only(n_nodes)),
                Stop::Never,
            );
            assert_answers_as_reported(&found, &pos, 1);
            assert_within_its_nodes(&found, n_nodes);
        }
    }
}

// 24. a node limit ends the search by itself: with no depth, no time and nobody lowering the run
//     flag, a search of 20,000 positions returns within 5 s where there is plenty to search
#[test]
fn a_node_limit_ends_the_search_by_itself() {
    for (name, pos) in busy_positions() {
        let found = search(
            AbEngine::new(),
            &pos,
            1,
            Some(nodes_only(20_000)),
            Stop::Never,
        );
        let last = assert_answers_as_reported(&found, &pos, 1);
        assert!(last >= 1, "{name}: no depth was finished in 20,000 nodes");
        assert!(
            found.after_stop.is_none(),
            "the test's own check: {name}, the run flag was lowered"
        );
        assert!(
            found.elapsed <= ENDS_WITHIN,
            "{name}: 20,000 nodes returned after {:?}",
            found.elapsed
        );
    }
}

// 25. a search that its nodes ended answers with what its last report describes: as many
//     different legal moves as asked for (every legal move when there are fewer), the first one
//     the first move of the last report's line; the same moves come through `get_moves`
#[test]
fn a_search_ended_by_its_nodes_answers_as_its_last_report_says() {
    for (name, pos) in positions() {
        let more_than_legal = legal(&pos).len() + 1;
        for n in [1, 3, more_than_legal] {
            let found = search(
                AbEngine::new(),
                &pos,
                n,
                Some(nodes_only(3_000)),
                Stop::Never,
            );
            let last = assert_answers_as_reported(&found, &pos, n);
            assert!(
                last >= 1,
                "{name}, {n} asked: no depth was finished in 3,000 nodes"
            );
            assert_within_its_nodes(&found, 3_000);

            let searched = pos.clone();
            let context = format!("get_moves, 3,000 nodes, {n} asked, in {}", pos.to_fen());
            let done = guarded(AbEngine::new(), None, &context, move |engine| {
                engine.get_moves(&searched, n, Some(nodes_only(3_000)))
            });
            assert_eq!(
                texts(&done.result),
                texts(&found.answer),
                "{name}, {n} asked: get_moves (left) against get_moves_with_info (right)"
            );
        }
    }
}

// 26. a node limit gives the same search every time: the same position with the same limit has
//     the same answer and the same reports (depths, nodes, lines) on two new engines, and again
//     on an engine that has searched before
#[test]
fn the_same_node_limit_gives_the_same_answer_and_reports_every_time() {
    for (name, pos) in positions() {
        let first = search(
            AbEngine::new(),
            &pos,
            3,
            Some(nodes_only(5_000)),
            Stop::Never,
        );
        assert_answers_as_reported(&first, &pos, 3);
        let second = search(
            AbEngine::new(),
            &pos,
            3,
            Some(nodes_only(5_000)),
            Stop::Never,
        );
        assert_eq!(
            texts(&first.answer),
            texts(&second.answer),
            "{name}: the answers of two new engines"
        );
        assert_eq!(
            reported(&first),
            reported(&second),
            "{name}: the reports of two new engines"
        );

        let reused = search(second.engine, &pos, 3, Some(nodes_only(5_000)), Stop::Never);
        assert_eq!(
            texts(&first.answer),
            texts(&reused.answer),
            "{name}: a new engine (left) against an engine that searched before (right)"
        );
        assert_eq!(
            reported(&first),
            reported(&reused),
            "{name}: the reports of a new engine (left) against an engine that searched before \
             (right)"
        );
    }
}

// 27. more nodes never give a shallower answer: the last reported depth with 20,000 nodes is at
//     least the one with 500, in the same position; and where there is plenty to search, 20,000
//     nodes are enough to finish depth 2
#[test]
fn more_nodes_are_never_shallower() {
    for (name, pos) in positions().into_iter().take(3) {
        let few = search(AbEngine::new(), &pos, 1, Some(nodes_only(500)), Stop::Never);
        let many = search(
            AbEngine::new(),
            &pos,
            1,
            Some(nodes_only(20_000)),
            Stop::Never,
        );
        let shallow = assert_answers_as_reported(&few, &pos, 1);
        let deep = assert_answers_as_reported(&many, &pos, 1);
        assert!(
            deep >= shallow,
            "{name}: depth {deep} with 20,000 nodes, depth {shallow} with 500"
        );
        // the first two positions are the busy ones
        if name == "start" || name == "Kiwipete" {
            assert!(deep >= 2, "{name}: depth {deep} with 20,000 nodes");
        }
    }
}

// 28. too few nodes to finish depth 1 (none, or a single one): the answer is the first legal
//     moves in move generation order, as many as asked for; there is one report, with depth 0,
//     no more nodes than the limit, and a line that starts with the answer's first move. The same
//     with a depth next to the node limit. A position with one legal move is left out for a
//     single node: there one node is enough for depth 1
#[test]
fn too_few_nodes_for_depth_1_answer_with_the_first_legal_moves() {
    for (name, pos) in positions() {
        let allowed = legal(&pos);
        for n in [1, 3, allowed.len() + 1] {
            let expected = texts(&allowed[..n.min(allowed.len())]);
            for n_nodes in [0, 1] {
                if n_nodes == 1 && allowed.len() == 1 {
                    continue;
                }
                for limits in [nodes_only(n_nodes), with_nodes(Some(5), n_nodes, None)] {
                    let found = search(AbEngine::new(), &pos, n, Some(limits), Stop::Never);
                    assert_eq!(
                        texts(&found.answer),
                        expected,
                        "{name}, {limits:?}, {n} asked: the answer (left) against the first \
                         legal moves (right)"
                    );
                    let depths: Vec<u32> = found.reports.iter().map(|info| info.depth).collect();
                    assert_eq!(
                        depths,
                        [0],
                        "{name}, {limits:?}, {n} asked: the reported depths"
                    );
                    assert_eq!(
                        found.reports[0].pv.first().map(|mv| mv.to_string()),
                        expected.first().cloned(),
                        "{name}, {limits:?}, {n} asked: the line {:?}",
                        texts(&found.reports[0].pv)
                    );
                    assert_within_its_nodes(&found, n_nodes);
                }
            }
        }
    }
}

// 29. a depth and a node limit, whichever comes first: depth 2 with far more nodes than it needs
//     ends with a last report of depth 2; a depth out of reach with 2,000 nodes ends by the
//     nodes, below that depth
#[test]
fn a_depth_and_a_node_limit_end_the_search_at_whichever_comes_first() {
    for (name, pos) in positions() {
        let by_depth = search(
            AbEngine::new(),
            &pos,
            1,
            Some(with_nodes(Some(2), NODES_OUT_OF_REACH, None)),
            Stop::Never,
        );
        let last = assert_answers_as_reported(&by_depth, &pos, 1);
        assert_eq!(last, 2, "{name}: the last reported depth");

        let by_nodes = search(
            AbEngine::new(),
            &pos,
            1,
            Some(with_nodes(Some(OUT_OF_REACH), 2_000, None)),
            Stop::Never,
        );
        let last = assert_answers_as_reported(&by_nodes, &pos, 1);
        assert_within_its_nodes(&by_nodes, 2_000);
        assert!(
            last < OUT_OF_REACH,
            "the test's own check: {name} reached depth {OUT_OF_REACH} in 2,000 nodes"
        );
        assert!(
            by_nodes.elapsed <= ENDS_WITHIN,
            "{name}: depth {OUT_OF_REACH} with 2,000 nodes returned after {:?}",
            by_nodes.elapsed
        );
    }
}

// 30. a time and a node limit, whichever comes first: 1,000 nodes with 5 s return long before
//     the time is over; far more nodes than 100 ms can search return within 100 ms of the time
#[test]
fn a_time_and_a_node_limit_end_the_search_at_whichever_comes_first() {
    for (name, pos) in positions() {
        let by_nodes = search(
            AbEngine::new(),
            &pos,
            1,
            Some(with_nodes(None, 1_000, Some(5000))),
            Stop::Never,
        );
        assert_answers_as_reported(&by_nodes, &pos, 1);
        assert_within_its_nodes(&by_nodes, 1_000);
        assert!(
            by_nodes.elapsed < Duration::from_secs(2),
            "{name}: 1,000 nodes with 5 s returned after {:?}",
            by_nodes.elapsed
        );

        let by_time = search(
            AbEngine::new(),
            &pos,
            1,
            Some(with_nodes(None, NODES_OUT_OF_REACH, Some(100))),
            Stop::Never,
        );
        assert_answers_as_reported(&by_time, &pos, 1);
        assert_not_late(&by_time, Duration::from_millis(100));
    }
}

// 31. the answer does not depend on the node limit: a search that its nodes ended, with a last
//     report of depth D, starts its answer with the same move as a search to depth D only
#[test]
fn a_search_ended_by_its_nodes_answers_like_a_search_to_the_depth_it_reached() {
    for (_, pos) in positions() {
        let counted = search(
            AbEngine::new(),
            &pos,
            1,
            Some(nodes_only(10_000)),
            Stop::Never,
        );
        assert_answers_as_reported(&counted, &pos, 1);
        assert_same_first_move_as_its_depth(&counted, &pos);
    }
}

// 32. no legal move, nothing to answer: at checkmate and at stalemate the engine returns no moves
//     and reports nothing, whatever the node limit
#[test]
fn no_moves_and_no_report_without_a_legal_move_whatever_the_node_limit() {
    for (name, pos) in positions_without_a_move() {
        for n_nodes in [0, 1, 1_000, NODES_OUT_OF_REACH] {
            for n in [1, 5] {
                let found = search(
                    AbEngine::new(),
                    &pos,
                    n,
                    Some(nodes_only(n_nodes)),
                    Stop::Never,
                );
                assert!(
                    found.answer.is_empty(),
                    "{name}, {n_nodes} nodes, {n} asked: {:?}",
                    texts(&found.answer)
                );
                assert!(
                    found.reports.is_empty(),
                    "{name}, {n_nodes} nodes, {n} asked: reported {:?}",
                    found.reports
                );
                assert_not_late(&found, Duration::ZERO);
            }
        }
    }
}

// 33. lowering the run flag ends a search promptly when it has far more nodes left than it can
//     search, with or without a depth out of reach next to them
#[test]
fn lowering_the_flag_ends_a_search_that_has_nodes_left() {
    let unreached = [
        nodes_only(NODES_OUT_OF_REACH),
        with_nodes(Some(OUT_OF_REACH), NODES_OUT_OF_REACH, None),
    ];
    for (name, pos) in busy_positions() {
        for limits in unreached {
            let stopped = search(
                AbEngine::new(),
                &pos,
                3,
                Some(limits),
                Stop::After(BEFORE_STOP),
            );
            assert_stopped_promptly(&stopped);
            let last = assert_answers_as_reported(&stopped, &pos, 3);
            assert!(
                (1..OUT_OF_REACH).contains(&last),
                "{name}, {limits:?}: the last reported depth is {last}"
            );
        }
    }
}

// 34. without a node limit nothing is cut short: a search to depth 3 answers and reports the
//     same, report for report, with no node limit as with far more nodes than it needs
#[test]
fn no_node_limit_searches_like_a_node_limit_out_of_reach() {
    for (name, pos) in positions() {
        let unlimited = search(AbEngine::new(), &pos, 3, Some(depth_only(3)), Stop::Never);
        let last = assert_answers_as_reported(&unlimited, &pos, 3);
        assert_eq!(last, 3, "{name}: the last reported depth");
        let limited = search(
            AbEngine::new(),
            &pos,
            3,
            Some(with_nodes(Some(3), NODES_OUT_OF_REACH, None)),
            Stop::Never,
        );
        assert_eq!(
            texts(&unlimited.answer),
            texts(&limited.answer),
            "{name}: no node limit (left) against a node limit out of reach (right)"
        );
        assert_eq!(
            unlimited.reports, limited.reports,
            "{name}: the reports with no node limit (left) against a node limit out of reach \
             (right)"
        );
    }
}

// 35. a search that ends by itself leaves the run flag up: after a depth, a time, a time of zero,
//     a node limit, too few nodes for depth 1, and in a position without a legal move, the flag
//     is up at every report and afterwards; the same through `get_moves`
#[test]
fn a_search_that_ends_by_itself_leaves_the_flag_up() {
    let all_limits = [
        depth_only(2),
        time_only(100),
        time_only(0),
        limits(Some(2), Some(5000)),
        nodes_only(2_000),
        nodes_only(0),
    ];
    let mut all_positions = positions();
    all_positions.extend(positions_without_a_move());
    for (name, pos) in all_positions {
        for limits in all_limits {
            let found = search(AbEngine::new(), &pos, 1, Some(limits), Stop::Never);
            assert_answers_as_reported(&found, &pos, 1);
            assert!(
                found.flag_at_reports.iter().all(|&up| up),
                "{name}, {limits:?}: the run flag at each report: {:?}",
                found.flag_at_reports
            );
            assert!(
                found.flag_after,
                "{name}, {limits:?}: the run flag is down after a search that ended by itself"
            );
        }

        let searched = pos.clone();
        let context = format!("get_moves, depth 2, in {}", pos.to_fen());
        let done = guarded(AbEngine::new(), None, &context, move |engine| {
            engine.get_moves(&searched, 1, Some(depth_only(2)))
        });
        assert!(
            done.engine.run_flag().load(Ordering::Relaxed),
            "{name}: the run flag is down after get_moves ended by itself"
        );
    }
}

// 36. a search that the run flag ended leaves the flag down, whether it was lowered from outside
//     or from inside a report, and whatever limits the search had left
#[test]
fn a_search_ended_by_the_flag_leaves_the_flag_down() {
    for (name, pos) in positions() {
        for stop in [Stop::After(BEFORE_STOP), Stop::AtReport(1)] {
            for limits in [no_limit(), limits(Some(OUT_OF_REACH), Some(5000))] {
                let stopped = search(AbEngine::new(), &pos, 1, Some(limits), stop);
                assert_stopped_promptly(&stopped);
                assert_answers_as_reported(&stopped, &pos, 1);
                assert!(
                    !stopped.flag_after,
                    "{name}, {limits:?}, {stop:?}: the run flag is up after a search that it \
                     ended"
                );
            }
        }
    }
}

// 37. a flag lowered before an engine's first search stays lowered until the caller raises it:
//     two searches in a row return at once, and after the caller has raised the flag the next
//     one finishes depth 2, leaves the flag up and answers like a new engine
#[test]
fn a_lowered_flag_stays_lowered_until_the_caller_raises_it() {
    for (name, pos) in positions() {
        let first = search(
            engine_with_its_flag_down(),
            &pos,
            3,
            Some(no_limit()),
            Stop::Never,
        );
        assert_returned_at_once(&first, &pos, 3);
        let second = search(first.engine, &pos, 3, Some(depth_only(2)), Stop::Never);
        assert_returned_at_once(&second, &pos, 3);

        second.engine.run_flag().store(true, Ordering::Relaxed);
        let raised = search(second.engine, &pos, 3, Some(depth_only(2)), Stop::Never);
        let last = assert_answers_as_reported(&raised, &pos, 3);
        assert_eq!(
            last, 2,
            "{name}: the last reported depth once the flag was raised"
        );
        assert!(
            raised.flag_after,
            "{name}: the run flag is down after the search that followed the raise"
        );
        let fresh = search(AbEngine::new(), &pos, 3, Some(depth_only(2)), Stop::Never);
        assert_eq!(
            texts(&raised.answer),
            texts(&fresh.answer),
            "{name}: after the flag was raised (left) against a new engine (right)"
        );
    }
}

// 38. a flag lowered before the search, through `get_moves`: the same first legal moves in move
//     generation order, at once, and the flag is still down afterwards
#[test]
fn a_flag_lowered_before_the_search_is_obeyed_through_get_moves() {
    for (name, pos) in positions() {
        let allowed = legal(&pos);
        for n in [1, 3, allowed.len() + 1] {
            let searched = pos.clone();
            let context = format!("get_moves, flag down, {n} asked, in {}", pos.to_fen());
            let done = guarded(engine_with_its_flag_down(), None, &context, move |engine| {
                engine.get_moves(&searched, n, Some(no_limit()))
            });
            assert_eq!(
                texts(&done.result),
                texts(&allowed[..n.min(allowed.len())]),
                "{name}, {n} asked: get_moves (left) against the first legal moves (right)"
            );
            assert!(
                done.elapsed <= AT_ONCE,
                "{name}, {n} asked: returned after {:?}",
                done.elapsed
            );
            assert!(
                !done.engine.run_flag().load(Ordering::Relaxed),
                "{name}, {n} asked: the run flag is up after get_moves found it down"
            );
        }
    }
}
