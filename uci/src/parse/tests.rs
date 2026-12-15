//! Tests of `parse_command`, the reading of one GUI line into a `Command`:
//! - finding the command word (words before it skipped, args never taken for a command)
//! - commands without arguments, and the ignored ones
//! - `position` (startpos / fen, moves), `setoption` (name / value), `go` (limits, clock times)
//! - the errors and their `info string` text
//!
//! **Why this is a unit test.** `parse_command` is crate-only (not part of the public API), so
//! the `uci/tests/` folder cannot reach it. This file is a test-only child module of `parse`
//! (`#[cfg(test)] mod tests;`), like `board/src/attacks/cross_tests.rs`. The commands' behaviour
//! end to end is tested through `uci::run` in `uci/tests/`.
//!
//! Run only these: `cargo test -p uci parse::tests`

use std::time::Duration;

use engine_api::SearchLimits;

// everything in parse.rs, the private items too
use super::*;
use crate::clock::Clock;

/// The command of a line that must parse without error.
fn parse(line: &str) -> Option<Command> {
    match parse_command(line) {
        Ok(command) => command,
        Err(error) => panic!("{line:?} gave {error:?}"),
    }
}

/// A `Position` command, for short expected values.
fn position(start: PositionStart, moves: &[&str]) -> Command {
    Command::Position {
        start,
        moves: moves.iter().map(|m| m.to_string()).collect(),
    }
}

/// A `SetOption` command, for short expected values.
fn set_option(name: &str, value: &str) -> Command {
    Command::SetOption {
        name: name.to_string(),
        value: value.to_string(),
    }
}

/// `SearchLimits` with only the given fields set.
fn limits(depth: Option<u32>, nodes: Option<u64>, time_ms: Option<u64>) -> SearchLimits {
    SearchLimits {
        depth,
        nodes,
        time: time_ms.map(Duration::from_millis),
    }
}

/// The limits of the `Go` command of a line.
fn go(line: &str) -> Option<SearchLimits> {
    match parse(line) {
        Some(Command::Go { limits, .. }) => limits,
        other => panic!("{line:?} gave {other:?}, not a Go"),
    }
}

/// The limits and the clock of the `Go` command of a line.
fn go_with_clock(line: &str) -> (Option<SearchLimits>, Clock) {
    match parse(line) {
        Some(Command::Go { limits, clock }) => (limits, clock),
        other => panic!("{line:?} gave {other:?}, not a Go"),
    }
}

/// The clock of the `Go` command of a line.
fn go_clock(line: &str) -> Clock {
    go_with_clock(line).1
}

/// A `Clock` from milliseconds: the two times (`None`: not given) and the two increments.
fn clock(
    white_time_ms: Option<u64>,
    black_time_ms: Option<u64>,
    white_increment_ms: u64,
    black_increment_ms: u64,
) -> Clock {
    Clock {
        white_time: white_time_ms.map(Duration::from_millis),
        black_time: black_time_ms.map(Duration::from_millis),
        white_increment: Duration::from_millis(white_increment_ms),
        black_increment: Duration::from_millis(black_increment_ms),
    }
}

// ---- finding the command ----

#[test]
fn a_line_without_a_command_word_is_none() {
    for line in [
        "",
        "   ",
        "\t",
        "\r",
        "foo",
        "foo bar baz",
        "hello\tworld\r",
    ] {
        assert_eq!(parse(line), None, "{line:?}");
    }
}

#[test]
fn commands_are_case_sensitive() {
    for line in ["UCI", "IsReady", "QUIT", "Go depth 3", "POSITION startpos"] {
        assert_eq!(parse(line), None, "{line:?}");
    }
}

#[test]
fn words_before_the_command_are_skipped() {
    let cases = [
        ("joho debug on", Command::Ignored),
        ("foo isready", Command::IsReady),
        ("foo bar quit", Command::Quit),
        (
            "x position startpos moves e2e4",
            position(PositionStart::StartPos, &["e2e4"]),
        ),
        (
            "junk go depth 3",
            Command::Go {
                limits: Some(limits(Some(3), None, None)),
                clock: Clock::default(),
            },
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

#[test]
fn an_argument_that_is_a_command_word_is_not_taken_for_a_command() {
    let cases = [
        ("setoption name isready value 1", set_option("isready", "1")),
        ("setoption name quit value stop", set_option("quit", "stop")),
        ("isready quit", Command::IsReady),
        (
            "go depth 3 stop",
            Command::Go {
                limits: Some(limits(Some(3), None, None)),
                clock: Clock::default(),
            },
        ),
        (
            "position startpos moves quit",
            position(PositionStart::StartPos, &["quit"]),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

#[test]
fn tabs_extra_spaces_and_a_trailing_carriage_return_do_not_matter() {
    let cases = [
        ("isready\r", Command::IsReady),
        ("  \t uci \t ", Command::Uci),
        ("quit\r\n", Command::Quit),
        (
            "position\tstartpos  moves\te2e4   e7e5\r",
            position(PositionStart::StartPos, &["e2e4", "e7e5"]),
        ),
        (
            "setoption\tname  Hash\tvalue  64\r",
            set_option("Hash", "64"),
        ),
        (
            "go\tdepth\t7\r",
            Command::Go {
                limits: Some(limits(Some(7), None, None)),
                clock: Clock::default(),
            },
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

// ---- commands without arguments ----

#[test]
fn commands_without_arguments_are_read() {
    let cases = [
        ("uci", Command::Uci),
        ("isready", Command::IsReady),
        ("ucinewgame", Command::UciNewGame),
        ("stop", Command::Stop),
        ("quit", Command::Quit),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

#[test]
fn words_after_a_command_without_arguments_are_ignored() {
    let cases = [
        ("uci please", Command::Uci),
        ("isready now", Command::IsReady),
        ("ucinewgame 1 2 3", Command::UciNewGame),
        ("stop it", Command::Stop),
        ("quit now please", Command::Quit),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

#[test]
fn debug_register_and_ponderhit_are_ignored() {
    for line in [
        "debug",
        "debug on",
        "debug off",
        "register",
        "register later",
        "register name Stefan code 4359874324",
        "ponderhit",
        "ponderhit extra",
    ] {
        assert_eq!(parse(line), Some(Command::Ignored), "{line:?}");
    }
}

// ---- position ----

#[test]
fn position_startpos_has_no_moves() {
    assert_eq!(
        parse("position startpos"),
        Some(position(PositionStart::StartPos, &[]))
    );
}

#[test]
fn position_startpos_moves_are_kept_as_written() {
    // the type is spelled out: the move lists have different lengths
    let cases: [(&str, &[&str]); 4] = [
        ("position startpos moves e2e4 e7e5", &["e2e4", "e7e5"]),
        ("position startpos moves zzz", &["zzz"]),
        (
            "position startpos moves e2e4 e7e5 g1f3 b8c6 f1b5",
            &["e2e4", "e7e5", "g1f3", "b8c6", "f1b5"],
        ),
        ("position startpos moves E2E4 e7e8Q", &["E2E4", "e7e8Q"]),
    ];
    for (line, moves) in cases {
        assert_eq!(
            parse(line),
            Some(position(PositionStart::StartPos, moves)),
            "{line:?}"
        );
    }
}

#[test]
fn a_promotion_move_is_kept_as_written() {
    assert_eq!(
        parse("position startpos moves e7e8q a2a1n"),
        Some(position(PositionStart::StartPos, &["e7e8q", "a2a1n"]))
    );
}

#[test]
fn moves_with_nothing_after_it_gives_no_moves() {
    for line in ["position startpos moves", "position startpos moves   \r"] {
        assert_eq!(
            parse(line),
            Some(position(PositionStart::StartPos, &[])),
            "{line:?}"
        );
    }
}

#[test]
fn words_between_startpos_and_moves_are_skipped() {
    assert_eq!(
        parse("position startpos foo bar moves e2e4"),
        Some(position(PositionStart::StartPos, &["e2e4"]))
    );
}

#[test]
fn without_the_word_moves_there_are_no_moves() {
    for line in [
        "position startpos e2e4",
        "position startpos e2e4 e7e5",
        "position startpos move e2e4",
    ] {
        assert_eq!(
            parse(line),
            Some(position(PositionStart::StartPos, &[])),
            "{line:?}"
        );
    }
}

#[test]
fn position_fen_joins_the_fen_words_with_one_space() {
    let fen = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1";
    assert_eq!(
        parse(&format!("position fen {fen}")),
        Some(position(PositionStart::Fen(fen.to_string()), &[]))
    );
}

#[test]
fn position_fen_with_moves_stops_the_fen_at_moves() {
    assert_eq!(
        parse("position fen 8/8/8/8/8/8/8/K6k  w - - 0 1 moves a1a2"),
        Some(position(
            PositionStart::Fen("8/8/8/8/8/8/8/K6k w - - 0 1".to_string()),
            &["a1a2"]
        ))
    );
}

#[test]
fn position_fen_with_tabs_is_joined_with_one_space() {
    assert_eq!(
        parse("position fen 8/8/8/8/8/8/8/K6k\tw\t-  -\t0 1\r"),
        Some(position(
            PositionStart::Fen("8/8/8/8/8/8/8/K6k w - - 0 1".to_string()),
            &[]
        ))
    );
}

#[test]
fn a_four_field_fen_is_taken_as_written() {
    assert_eq!(
        parse("position fen 8/8/8/8/8/8/8/K6k w - - moves a1b1"),
        Some(position(
            PositionStart::Fen("8/8/8/8/8/8/8/K6k w - -".to_string()),
            &["a1b1"]
        ))
    );
}

#[test]
fn the_fen_is_not_validated() {
    let cases: [(&str, &str, &[&str]); 4] = [
        ("position fen garbage", "garbage", &[]),
        ("position fen", "", &[]),
        ("position fen moves e2e4", "", &["e2e4"]),
        ("position fen not a fen moves zzz", "not a fen", &["zzz"]),
    ];
    for (line, fen, moves) in cases {
        assert_eq!(
            parse(line),
            Some(position(PositionStart::Fen(fen.to_string()), moves)),
            "{line:?}"
        );
    }
}

#[test]
fn position_without_startpos_or_fen_right_after_it_is_an_error() {
    for line in [
        "position",
        "position   \r",
        "position foo startpos",
        "position foo fen 8/8/8/8/8/8/8/K6k w - - 0 1",
        "position moves e2e4",
    ] {
        assert_eq!(
            parse_command(line),
            Err(ParseError::MissingPositionStart),
            "{line:?}"
        );
    }
}

// ---- setoption ----

#[test]
fn setoption_reads_the_name_and_the_value() {
    assert_eq!(
        parse("setoption name Hash value 64"),
        Some(set_option("Hash", "64"))
    );
}

#[test]
fn setoption_names_and_values_may_contain_spaces() {
    let cases = [
        ("setoption name Clear Hash", set_option("Clear Hash", "")),
        (
            "setoption name Style value very  sharp",
            set_option("Style", "very sharp"),
        ),
        (
            "setoption name My  Long\tName value a b  c",
            set_option("My Long Name", "a b c"),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

#[test]
fn setoption_without_a_value_has_an_empty_value() {
    let cases = [
        ("setoption name Ponder", set_option("Ponder", "")),
        ("setoption name Ponder value", set_option("Ponder", "")),
        ("setoption name Ponder value   \r", set_option("Ponder", "")),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

#[test]
fn setoption_with_an_empty_name_is_not_an_error() {
    let cases = [
        ("setoption name", set_option("", "")),
        ("setoption name value 5", set_option("", "5")),
    ];
    for (line, expected) in cases {
        assert_eq!(parse(line), Some(expected), "{line:?}");
    }
}

#[test]
fn setoption_skips_words_before_name() {
    assert_eq!(
        parse("setoption foo bar name Hash value 32"),
        Some(set_option("Hash", "32"))
    );
}

#[test]
fn setoption_keeps_the_case_as_written() {
    assert_eq!(
        parse("setoption name HASH value True"),
        Some(set_option("HASH", "True"))
    );
}

#[test]
fn setoption_without_name_is_an_error() {
    for line in ["setoption", "setoption value 5", "setoption Hash 64"] {
        assert_eq!(
            parse_command(line),
            Err(ParseError::MissingOptionName),
            "{line:?}"
        );
    }
}

// ---- go ----

#[test]
fn go_reads_each_limit_alone() {
    let cases = [
        ("go depth 5", limits(Some(5), None, None)),
        ("go nodes 100000", limits(None, Some(100_000), None)),
        ("go movetime 250", limits(None, None, Some(250))),
    ];
    for (line, expected) in cases {
        assert_eq!(go(line), Some(expected), "{line:?}");
    }
}

#[test]
fn go_reads_limits_in_any_order_and_combination() {
    let cases = [
        ("go depth 5 nodes 1000", limits(Some(5), Some(1000), None)),
        ("go nodes 1000 depth 5", limits(Some(5), Some(1000), None)),
        ("go movetime 100 depth 2", limits(Some(2), None, Some(100))),
        (
            "go nodes 7 movetime 3000 depth 9",
            limits(Some(9), Some(7), Some(3000)),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(go(line), Some(expected), "{line:?}");
    }
}

#[test]
fn go_reads_large_node_counts() {
    // more than a u32 holds
    assert_eq!(
        go("go nodes 10000000000"),
        Some(limits(None, Some(10_000_000_000), None))
    );
}

#[test]
fn go_without_depth_nodes_or_movetime_has_no_limits() {
    for line in [
        "go",
        "go infinite",
        "go ponder",
        "go wtime 1000 btime 1000 winc 10 binc 10 movestogo 20",
        "go mate 3",
        "go searchmoves e2e4 d2d4",
    ] {
        assert_eq!(go(line), None, "{line:?}");
    }
}

#[test]
fn clock_words_take_their_number_with_them() {
    let cases = [
        ("go wtime 5000 depth 3", limits(Some(3), None, None)),
        ("go btime 5000 nodes 10", limits(None, Some(10), None)),
        (
            "go winc 100 binc 100 movetime 50",
            limits(None, None, Some(50)),
        ),
        ("go movestogo 20 depth 4", limits(Some(4), None, None)),
        ("go mate 3 depth 6", limits(Some(6), None, None)),
    ];
    for (line, expected) in cases {
        assert_eq!(go(line), Some(expected), "{line:?}");
    }
}

#[test]
fn a_limit_word_without_a_number_is_skipped() {
    for line in [
        "go depth",
        "go depth abc",
        "go depth -1",
        "go nodes",
        "go nodes x",
        "go movetime",
        "go movetime soon",
    ] {
        assert_eq!(go(line), None, "{line:?}");
    }
}

#[test]
fn the_word_after_a_limit_without_a_number_is_still_read() {
    let cases = [
        ("go depth movetime 100", limits(None, None, Some(100))),
        ("go nodes depth 3", limits(Some(3), None, None)),
        ("go movetime nodes 50", limits(None, Some(50), None)),
    ];
    for (line, expected) in cases {
        assert_eq!(go(line), Some(expected), "{line:?}");
    }
}

#[test]
fn go_skips_unknown_words_ponder_infinite_and_searchmoves() {
    let cases = [
        ("go foo depth 4 bar", limits(Some(4), None, None)),
        ("go ponder depth 4", limits(Some(4), None, None)),
        ("go infinite nodes 99", limits(None, Some(99), None)),
        ("go searchmoves movetime 10", limits(None, None, Some(10))),
    ];
    for (line, expected) in cases {
        assert_eq!(go(line), Some(expected), "{line:?}");
    }
}

#[test]
fn a_limit_given_twice_keeps_the_last_one() {
    let cases = [
        ("go depth 2 depth 5", limits(Some(5), None, None)),
        ("go nodes 10 nodes 20", limits(None, Some(20), None)),
        (
            "go movetime 10 depth 1 movetime 30",
            limits(Some(1), None, Some(30)),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(go(line), Some(expected), "{line:?}");
    }
}

// ---- go: clock times ----

#[test]
fn go_reads_each_clock_word_alone_in_milliseconds() {
    let cases = [
        ("go wtime 3000", clock(Some(3000), None, 0, 0)),
        ("go btime 4000", clock(None, Some(4000), 0, 0)),
        ("go winc 100", clock(None, None, 100, 0)),
        ("go binc 200", clock(None, None, 0, 200)),
    ];
    for (line, expected) in cases {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn go_reads_the_four_clock_words_together_in_any_order() {
    let expected = clock(Some(300_000), Some(295_000), 2000, 1000);
    for line in [
        "go wtime 300000 btime 295000 winc 2000 binc 1000",
        "go binc 1000 winc 2000 btime 295000 wtime 300000",
        "go winc 2000 wtime 300000 binc 1000 btime 295000",
        "go btime 295000 binc 1000 wtime 300000 winc 2000",
    ] {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn go_reads_a_clock_of_zero_and_a_very_large_clock() {
    let day_ms = 24 * 60 * 60 * 1000;
    let cases = [
        ("go wtime 0 btime 0", clock(Some(0), Some(0), 0, 0)),
        ("go wtime 1 btime 1", clock(Some(1), Some(1), 0, 0)),
        (
            "go wtime 86400000 btime 86400000",
            clock(Some(day_ms), Some(day_ms), 0, 0),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn a_time_of_zero_is_not_a_missing_time() {
    assert_eq!(go_clock("go wtime 0").white_time, Some(Duration::ZERO));
    assert_eq!(go_clock("go wtime 0").black_time, None);
    assert_eq!(go_clock("go btime 0").black_time, Some(Duration::ZERO));
    assert_eq!(go_clock("go btime 0").white_time, None);
}

#[test]
fn go_without_clock_words_has_the_default_clock() {
    for line in [
        "go",
        "go infinite",
        "go ponder",
        "go depth 5",
        "go nodes 1000 movetime 200",
        "go movestogo 20",
        "go mate 3",
        "go searchmoves e2e4 d2d4",
    ] {
        assert_eq!(go_clock(line), Clock::default(), "{line:?}");
    }
}

#[test]
fn the_default_clock_has_no_times_and_zero_increments() {
    assert_eq!(Clock::default(), clock(None, None, 0, 0));
}

#[test]
fn a_missing_increment_is_zero_and_a_missing_time_is_none() {
    let cases = [
        (
            "go wtime 1000 btime 2000",
            clock(Some(1000), Some(2000), 0, 0),
        ),
        ("go wtime 1000 winc 10", clock(Some(1000), None, 10, 0)),
        ("go btime 2000 binc 20", clock(None, Some(2000), 0, 20)),
        ("go winc 10 binc 20", clock(None, None, 10, 20)),
        ("go wtime 1000 binc 20", clock(Some(1000), None, 0, 20)),
    ];
    for (line, expected) in cases {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn clock_words_alone_give_no_limits() {
    let cases = [
        (
            "go wtime 1000 btime 1000",
            clock(Some(1000), Some(1000), 0, 0),
        ),
        ("go wtime 1000", clock(Some(1000), None, 0, 0)),
        (
            "go wtime 1000 btime 1000 winc 10 binc 10",
            clock(Some(1000), Some(1000), 10, 10),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(go_with_clock(line), (None, expected), "{line:?}");
    }
}

#[test]
fn limits_and_clock_are_read_from_the_same_go() {
    let cases = [
        (
            "go depth 5 wtime 1000",
            limits(Some(5), None, None),
            clock(Some(1000), None, 0, 0),
        ),
        (
            "go wtime 1000 depth 5",
            limits(Some(5), None, None),
            clock(Some(1000), None, 0, 0),
        ),
        (
            "go movetime 200 wtime 1000",
            limits(None, None, Some(200)),
            clock(Some(1000), None, 0, 0),
        ),
        (
            "go btime 2000 nodes 77 binc 5",
            limits(None, Some(77), None),
            clock(None, Some(2000), 0, 5),
        ),
        (
            "go wtime 1000 depth 3 btime 2000 nodes 9 winc 10 movetime 50 binc 20",
            limits(Some(3), Some(9), Some(50)),
            clock(Some(1000), Some(2000), 10, 20),
        ),
    ];
    for (line, expected_limits, expected_clock) in cases {
        assert_eq!(
            go_with_clock(line),
            (Some(expected_limits), expected_clock),
            "{line:?}"
        );
    }
}

#[test]
fn a_negative_time_counts_as_zero() {
    let cases = [
        ("go wtime -500", clock(Some(0), None, 0, 0)),
        ("go btime -1", clock(None, Some(0), 0, 0)),
        ("go wtime -500 btime 2000", clock(Some(0), Some(2000), 0, 0)),
        (
            "go wtime 1000 btime -30000",
            clock(Some(1000), Some(0), 0, 0),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn a_negative_increment_counts_as_zero() {
    let cases = [
        ("go winc -100", clock(None, None, 0, 0)),
        ("go binc -100", clock(None, None, 0, 0)),
        (
            "go wtime 1000 winc -100 binc 20",
            clock(Some(1000), None, 0, 20),
        ),
        (
            "go btime 1000 binc -1 winc 10",
            clock(None, Some(1000), 10, 0),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn a_negative_clock_gives_no_limits() {
    assert_eq!(go("go wtime -500 btime -500 winc -10 binc -10"), None);
}

#[test]
fn a_clock_word_without_a_number_keeps_its_default() {
    let cases = [
        ("go wtime", Clock::default()),
        ("go btime", Clock::default()),
        ("go winc", Clock::default()),
        ("go binc", Clock::default()),
        ("go wtime soon", Clock::default()),
        ("go btime 1000 winc", clock(None, Some(1000), 0, 0)),
    ];
    for (line, expected) in cases {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn the_word_after_a_clock_word_without_a_number_is_still_read() {
    let cases = [
        ("go wtime btime 3000", None, clock(None, Some(3000), 0, 0)),
        ("go btime wtime 3000", None, clock(Some(3000), None, 0, 0)),
        ("go winc binc 20", None, clock(None, None, 0, 20)),
        ("go binc winc 10", None, clock(None, None, 10, 0)),
        (
            "go wtime depth 4",
            Some(limits(Some(4), None, None)),
            Clock::default(),
        ),
        ("go depth wtime 1000", None, clock(Some(1000), None, 0, 0)),
        (
            "go winc movetime 100 btime 2000",
            Some(limits(None, None, Some(100))),
            clock(None, Some(2000), 0, 0),
        ),
    ];
    for (line, expected_limits, expected_clock) in cases {
        assert_eq!(
            go_with_clock(line),
            (expected_limits, expected_clock),
            "{line:?}"
        );
    }
}

#[test]
fn the_number_of_movestogo_is_never_taken_for_a_clock_time() {
    let cases = [
        ("go movestogo 40 wtime 1000", clock(Some(1000), None, 0, 0)),
        (
            "go wtime 1000 movestogo 40 btime 2000",
            clock(Some(1000), Some(2000), 0, 0),
        ),
        ("go wtime 1000 movestogo 40", clock(Some(1000), None, 0, 0)),
        (
            "go wtime 1000 btime 2000 winc 10 binc 20 movestogo 40",
            clock(Some(1000), Some(2000), 10, 20),
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(go_with_clock(line), (None, expected), "{line:?}");
    }
}

#[test]
fn the_number_of_mate_is_never_taken_for_a_clock_time() {
    let cases = [
        ("go mate 3 wtime 1000", clock(Some(1000), None, 0, 0)),
        (
            "go btime 2000 mate 3 winc 10",
            clock(None, Some(2000), 10, 0),
        ),
        ("go binc 20 mate 3", clock(None, None, 0, 20)),
    ];
    for (line, expected) in cases {
        assert_eq!(go_with_clock(line), (None, expected), "{line:?}");
    }
}

#[test]
fn go_skips_unknown_words_ponder_and_infinite_around_the_clock() {
    let cases = [
        ("go foo wtime 1000 bar", clock(Some(1000), None, 0, 0)),
        ("go ponder btime 2000", clock(None, Some(2000), 0, 0)),
        ("go infinite winc 10 binc 20", clock(None, None, 10, 20)),
    ];
    for (line, expected) in cases {
        assert_eq!(go_clock(line), expected, "{line:?}");
    }
}

#[test]
fn tabs_and_a_trailing_carriage_return_do_not_matter_for_the_clock() {
    assert_eq!(
        go_with_clock("go\twtime  3000\tbtime 4000\r"),
        (None, clock(Some(3000), Some(4000), 0, 0))
    );
}

// ---- errors ----

#[test]
fn parse_errors_have_the_info_string_text() {
    assert_eq!(
        ParseError::MissingPositionStart.to_string(),
        "position needs startpos or fen"
    );
    assert_eq!(
        ParseError::MissingOptionName.to_string(),
        "setoption needs a name"
    );
}
