//! # PGN opening reader (arena)
//!
//! **What is tested.** `PgnReader::read`, through the `OpeningReader` trait: the text of a PGN
//! file goes in, and every game of it comes back as one `Opening`, in the order of the text.
//! - text without any game gives no openings;
//! - the shape of a game: with and without tag lines, with and without a result, every result
//!   token, move numbers in every form, any whitespace between tokens, `\n` and `\r\n` line
//!   endings, any number of blank lines;
//! - the start position: the normal one, or the one of a `[FEN "..."]` tag;
//! - the moves: pawn moves and captures, piece moves and captures, castling on both sides for both
//!   colors, promotions, en passant, moves that name the file, the rank or both, check and mate
//!   marks, and a move only one piece can legally make because the other one is pinned;
//! - several games in one text, a game with tags and no moves, and a sample of the real book;
//! - errors: a move that is not legal, a move more than one piece can make, a token that is not
//!   PGN move text, comments / side lines / `$` marks, a `[FEN]` tag that is not a position; the
//!   error says which game is wrong, counted from 1, and names the token;
//! - the whole downloaded book (ignored by default: the file is not in git).
//!
//! **How an opening is checked.** Its start position is compared as a FEN, its moves are compared
//! as UCI text (`e2e4`, `e7e8q`, castling as the king's move), every move must be one of
//! `legal_moves` of the position it is played in (that also checks the kind of move: capture,
//! castling, en passant, promotion), and the position after the last move is compared as a FEN.
//!
//! Run only these tests with `cargo test -p arena --test pgn_reader_tests`.

use arena::openings::{Opening, OpeningError, OpeningReader};
use arena::pgn::PgnReader;
use board::movegen::legal_moves;
use board::position::{Position, START_FEN};

/// How many openings the downloaded book has.
const BOOK_OPENINGS: usize = 34_700;

/// How many moves (half-moves) every opening of the downloaded book has.
const BOOK_OPENING_MOVES: usize = 16;

/// Where the downloaded book is.
const BOOK_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../openings/8moves_v3.pgn");

/// The moves of `1. e4 e5 2. Nf3 Nc6`, the game most of the tests about the shape of the text use.
const FOUR_MOVES: [&str; 4] = ["e2e4", "e7e5", "g1f3", "b8c6"];

/// The position after `1. e4 e5 2. Nf3 Nc6`.
const AFTER_FOUR_MOVES: &str = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3";

/// The position after `1. e4`, Black to move.
const AFTER_E4: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";

/// Both sides can castle on both sides: nothing stands between the kings and their rooks.
const CASTLING_BOTH_SIDES: &str = "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R w KQkq - 0 1";

/// A white pawn on a7 with a8 empty.
const WHITE_PAWN_ON_A7: &str = "4k3/P7/8/8/8/8/8/4K3 w - - 0 1";

/// A black pawn on a2 with a1 empty, Black to move.
const BLACK_PAWN_ON_A2: &str = "4k3/8/8/8/8/8/p7/4K3 b - - 0 1";

/// A white pawn on d7 that can step to d8 or capture the knight on e8.
const WHITE_PAWN_ON_D7_KNIGHT_ON_E8: &str = "4n3/3P4/8/8/8/8/k7/4K3 w - - 0 1";

/// White rooks on a1 and a5: both can move to a3.
const TWO_ROOKS_ON_THE_A_FILE: &str = "4k3/8/8/R7/8/8/8/R3K3 w - - 0 1";

/// White queens on e4, h4 and h1: all three can move to e1.
const THREE_QUEENS: &str = "1k6/8/8/8/4Q2Q/8/8/K6Q w - - 0 1";

/// White knights on b1 and e2 can both reach c3 by the way a knight moves, but the e2 knight
/// stands between its king and the black rook on e8.
const WHITE_KNIGHT_PINNED: &str = "4r1k1/8/8/8/8/8/4N3/1N2K3 w - - 0 1";

/// Like `WHITE_KNIGHT_PINNED` without the b1 knight: the only white knight is the pinned one.
const ONLY_KNIGHT_PINNED: &str = "4r1k1/8/8/8/8/8/4N3/4K3 w - - 0 1";

/// Black knights on d7 and g8 can both reach f6 by the way a knight moves, but the d7 knight
/// stands between its king and the white bishop on b5. Black to move.
const BLACK_KNIGHT_PINNED: &str = "4k1n1/3n4/8/1B6/8/8/8/4K3 b - - 0 1";

/// Two games as they are in the real book: 8 tag lines, a blank line, the moves wrapped over two
/// lines (a move number at the end of the first), a result, a blank line.
const BOOK_SAMPLE: &str = r#"[Event "?"]
[Site "?"]
[Date "2013.11.02"]
[Round "1"]
[White "Stockfish"]
[Black "Stockfish"]
[Result "1/2-1/2"]
[Eco "A07"]

1. Nf3 d5 2. g3 c6 3. Bg2 Nf6 4. d3 Bg4 5. h3 Bh5 6. b3 e6 7. Bb2 Qa5+ 8.
Qd2 Qxd2+ 1/2-1/2

[Event "?"]
[Site "?"]
[Date "2013.11.02"]
[Round "1"]
[White "Stockfish"]
[Black "Stockfish"]
[Result "1/2-1/2"]
[Eco "E15"]

1. d4 Nf6 2. c4 e6 3. Nf3 b6 4. g3 Ba6 5. Qa4 Bb7 6. Bg2 c5 7. dxc5 Bxc5 8.
O-O Be7 1/2-1/2

"#;

/// The moves of the first game of `BOOK_SAMPLE`.
const BOOK_SAMPLE_FIRST: [&str; 16] = [
    "g1f3", "d7d5", "g2g3", "c7c6", "f1g2", "g8f6", "d2d3", "c8g4", "h2h3", "g4h5", "b2b3", "e7e6",
    "c1b2", "d8a5", "d1d2", "a5d2",
];

/// The position after the first game of `BOOK_SAMPLE`.
const AFTER_BOOK_SAMPLE_FIRST: &str =
    "rn2kb1r/pp3ppp/2p1pn2/3p3b/8/1P1P1NPP/PBPqPPB1/RN2K2R w KQkq - 0 9";

/// The moves of the second game of `BOOK_SAMPLE`.
const BOOK_SAMPLE_SECOND: [&str; 16] = [
    "d2d4", "g8f6", "c2c4", "e7e6", "g1f3", "b7b6", "g2g3", "c8a6", "d1a4", "a6b7", "f1g2", "c7c5",
    "d4c5", "f8c5", "e1g1", "c5e7",
];

/// The position after the second game of `BOOK_SAMPLE`.
const AFTER_BOOK_SAMPLE_SECOND: &str =
    "rn1qk2r/pb1pbppp/1p2pn2/8/Q1P5/5NP1/PP2PPBP/RNB2RK1 w kq - 2 9";

/// The openings of `text`, which must be read without an error and have exactly `count` games.
fn read_n(text: &str, count: usize) -> Vec<Opening> {
    let openings = match PgnReader::new().read(text) {
        Ok(openings) => openings,
        Err(error) => panic!("reading failed with `{error}` for the text:\n{text}"),
    };
    assert_eq!(
        openings.len(),
        count,
        "wrong number of openings for the text:\n{text}"
    );
    openings
}

/// The error of reading `text`, which must not be readable.
fn read_error(text: &str) -> OpeningError {
    match PgnReader::new().read(text) {
        Ok(openings) => panic!(
            "expected an error, got {} opening(s) for the text:\n{text}",
            openings.len()
        ),
        Err(error) => error,
    }
}

/// The same position as `fen`, written the way `Position::to_fen` writes it.
fn as_written_by_the_board(fen: &str) -> String {
    Position::from_fen(fen)
        .unwrap_or_else(|error| panic!("the test's own FEN `{fen}` is wrong: {error:?}"))
        .to_fen()
}

/// Checks that `opening` starts from `start`, has exactly `moves` (UCI text) and that each of
/// its moves is a legal move of the position it is played in. Gives the position after the last
/// move, as a FEN.
fn assert_moves(opening: &Opening, start: &str, moves: &[&str]) -> String {
    assert_eq!(
        opening.start().to_fen(),
        as_written_by_the_board(start),
        "wrong start position"
    );
    let read: Vec<String> = opening.moves().iter().map(|mv| mv.to_string()).collect();
    assert_eq!(read, moves, "wrong moves from the start position {start}");
    replay(opening, "the opening")
}

/// Like `assert_moves`, and the position after the last move must be `end`.
fn assert_opening(opening: &Opening, start: &str, moves: &[&str], end: &str) {
    let reached = assert_moves(opening, start, moves);
    assert_eq!(
        reached, end,
        "wrong position after the moves {moves:?} from {start}"
    );
}

/// Reads `text`, which must hold exactly one game, and checks it with `assert_opening`.
fn assert_reads(text: &str, start: &str, moves: &[&str], end: &str) {
    let openings = read_n(text, 1);
    assert_opening(&openings[0], start, moves, end);
}

/// Plays the moves of `opening` from its start position, each of which must be a legal move of
/// the position it is played in. Gives the position after the last move, as a FEN. `name` says
/// which opening it is when a move is not legal.
fn replay(opening: &Opening, name: &str) -> String {
    let mut pos = opening.start().clone();
    for (index, &mv) in opening.moves().iter().enumerate() {
        let legal = legal_moves(&mut pos);
        assert!(
            legal.as_slice().contains(&mv),
            "{name}: move {} ({mv}) is not a legal move of {}",
            index + 1,
            pos.to_fen()
        );
        pos.make_move(mv);
    }
    pos.to_fen()
}

/// `text` with `\r\n` line endings instead of `\n`.
fn with_crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

// 1. Empty text has no games: reading it works and gives no openings.
#[test]
fn empty_text_gives_no_openings() {
    read_n("", 0);
}

// 2. Text that is only whitespace (spaces, tabs, line breaks of both kinds) has no games either.
#[test]
fn whitespace_only_text_gives_no_openings() {
    for text in [" ", "\n", "\n\n\n", "\r\n\r\n", " \t \n  \r\n\t\n"] {
        read_n(text, 0);
    }
}

// 3. A game that is only move text, without tag lines, is one opening from the normal start
//    position with the game's moves.
#[test]
fn a_game_without_tags_is_read_from_the_start_position() {
    assert_reads(
        "1. e4 e5 2. Nf3 Nc6 *\n",
        START_FEN,
        &FOUR_MOVES,
        AFTER_FOUR_MOVES,
    );
}

// 4. Tag lines before the moves do not change the opening: without a `[FEN]` tag it still starts
//    from the normal start position, and the tag values are not read as moves.
#[test]
fn tag_lines_before_the_moves_do_not_change_the_opening() {
    let text = "[Event \"Test match\"]\n\
                [Site \"?\"]\n\
                [Round \"1\"]\n\
                [Result \"1-0\"]\n\
                \n\
                1. e4 e5 2. Nf3 Nc6 1-0\n";
    assert_reads(text, START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
}

// 5. The result is optional: a game without one ends at the end of the text, with or without a
//    line break after its last move.
#[test]
fn a_game_without_a_result_ends_at_the_end_of_the_text() {
    for text in [
        "1. e4 e5 2. Nf3 Nc6",
        "1. e4 e5 2. Nf3 Nc6\n",
        "[Event \"?\"]\n\n1. e4 e5 2. Nf3 Nc6\n\n",
    ] {
        assert_reads(text, START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
    }
}

// 6. A game without a result also ends where the next game's tag line starts: the two games are
//    two openings.
#[test]
fn a_game_without_a_result_ends_at_the_next_games_tags() {
    let text = "[Event \"first\"]\n\
                \n\
                1. e4 e5 2. Nf3 Nc6\n\
                \n\
                [Event \"second\"]\n\
                \n\
                1. d4 d5 2. c4 e6\n";
    let openings = read_n(text, 2);
    assert_opening(&openings[0], START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
    assert_opening(
        &openings[1],
        START_FEN,
        &["d2d4", "d7d5", "c2c4", "e7e6"],
        "rnbqkbnr/ppp2ppp/4p3/3p4/2PP4/8/PP2PPPP/RNBQKBNR w KQkq - 0 3",
    );
}

// 7. Each of the four results (`1-0`, `0-1`, `1/2-1/2`, `*`) ends its game: the moves after it
//    belong to the next game, which starts from the start position again.
#[test]
fn every_result_token_ends_its_game() {
    let text = "1. e4 1-0\n\n1. d4 0-1\n\n1. c4 1/2-1/2\n\n1. Nf3 *\n";
    let openings = read_n(text, 4);
    for (opening, first_move) in openings.iter().zip(["e2e4", "d2d4", "c2c4", "g1f3"]) {
        assert_moves(opening, START_FEN, &[first_move]);
    }
}

// 8. A move number may be glued to its move (`1.e4`).
#[test]
fn a_move_number_glued_to_its_move_is_read() {
    assert_reads(
        "1.e4 e5 2.Nf3 Nc6 *\n",
        START_FEN,
        &FOUR_MOVES,
        AFTER_FOUR_MOVES,
    );
}

// 9. The black form of a move number (`1...`) is a move number too, and so is one with more than
//    one digit.
#[test]
fn black_move_numbers_and_long_move_numbers_are_read() {
    assert_reads(
        "1. e4 1... e5 2. Nf3 2... Nc6 *\n",
        START_FEN,
        &FOUR_MOVES,
        AFTER_FOUR_MOVES,
    );
    // the numbers are not checked against the game: this one counts from 12
    assert_reads(
        "12. e4 e5 13. Nf3 13... Nc6 *\n",
        START_FEN,
        &FOUR_MOVES,
        AFTER_FOUR_MOVES,
    );
}

// 10. Tokens are separated by any whitespace: several spaces, tabs, and line breaks in the middle
//     of the game, also between a move number and its move.
#[test]
fn any_whitespace_separates_the_tokens() {
    for text in [
        "1.  e4   e5  2.   Nf3  Nc6   *\n",
        "1.\te4\te5\t2.\tNf3\tNc6\t*\n",
        "1. e4\ne5\n2. Nf3\nNc6\n*\n",
        "1. e4 e5 2.\nNf3 Nc6 *\n",
        "1.\ne4\ne5\n2.\nNf3\nNc6\n*",
        "  \n\n 1. e4 e5 2. Nf3 Nc6 *  \n\n  ",
    ] {
        assert_reads(text, START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
    }
}

// 11. `\r\n` line endings give the same openings as `\n` line endings.
#[test]
fn crlf_line_endings_are_read() {
    let text = "[Event \"?\"]\n\
                [Result \"*\"]\n\
                \n\
                1. e4 e5 2.\n\
                Nf3 Nc6 *\n\
                \n\
                [Event \"?\"]\n\
                \n\
                1. d4 *\n";
    let openings = read_n(&with_crlf(text), 2);
    assert_opening(&openings[0], START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
    assert_moves(&openings[1], START_FEN, &["d2d4"]);
}

// 12. The number of blank lines does not matter: none between the tags and the moves, none
//     between two games, or several of them, give the same openings.
#[test]
fn the_number_of_blank_lines_does_not_matter() {
    let none = "[Event \"first\"]\n\
                1. e4 e5 2. Nf3 Nc6 1-0\n\
                [Event \"second\"]\n\
                1. d4 0-1\n";
    let many = "\n\n[Event \"first\"]\n\n\n\n\
                1. e4 e5 2. Nf3 Nc6 1-0\n\n\n\n\n\
                [Event \"second\"]\n\n\n\
                1. d4 0-1\n\n\n\n";
    for text in [none, many] {
        let openings = read_n(text, 2);
        assert_opening(&openings[0], START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
        assert_moves(&openings[1], START_FEN, &["d2d4"]);
    }
}

// 13. A game with a `[FEN "..."]` tag starts from that position, and its first move may be
//     Black's.
#[test]
fn a_fen_tag_gives_the_start_position() {
    let text =
        format!("[Event \"?\"]\n[FEN \"{AFTER_E4}\"]\n[Result \"*\"]\n\n1... e5 2. Nf3 Nc6 *\n");
    assert_reads(&text, AFTER_E4, &["e7e5", "g1f3", "b8c6"], AFTER_FOUR_MOVES);
}

// 14. The `[FEN]` tag belongs to its own game only: the game after it starts from the normal
//     start position again.
#[test]
fn a_fen_tag_does_not_carry_over_to_the_next_game() {
    let text = format!(
        "[FEN \"{WHITE_PAWN_ON_A7}\"]\n\n1. a8=Q+ *\n\n[Event \"?\"]\n\n1. e4 e5 2. Nf3 Nc6 *\n"
    );
    let openings = read_n(&text, 2);
    assert_moves(&openings[0], WHITE_PAWN_ON_A7, &["a7a8q"]);
    assert_opening(&openings[1], START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
}

// 15. Pawn captures and piece captures (`exd5`, `Qxd5`, `Bxc6`, `dxc6`) are read as captures.
#[test]
fn pawn_and_piece_captures_are_read() {
    assert_reads(
        "1. e4 d5 2. exd5 Qxd5 *\n",
        START_FEN,
        &["e2e4", "d7d5", "e4d5", "d8d5"],
        "rnb1kbnr/ppp1pppp/8/3q4/8/8/PPPP1PPP/RNBQKBNR w KQkq - 0 3",
    );
    assert_reads(
        "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Bxc6 dxc6 *\n",
        START_FEN,
        &[
            "e2e4", "e7e5", "g1f3", "b8c6", "f1b5", "a7a6", "b5c6", "d7c6",
        ],
        "r1bqkbnr/1pp2ppp/p1p5/4p3/4P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 0 5",
    );
}

// 16. King-side castling (`O-O`) is read for White and for Black: the king goes to the g-file and
//     the rook to the f-file.
#[test]
fn king_side_castling_is_read_for_both_colors() {
    assert_reads(
        "1. e4 e5 2. Nf3 Nf6 3. Be2 Be7 4. O-O O-O *\n",
        START_FEN,
        &[
            "e2e4", "e7e5", "g1f3", "g8f6", "f1e2", "f8e7", "e1g1", "e8g8",
        ],
        "rnbq1rk1/ppppbppp/5n2/4p3/4P3/5N2/PPPPBPPP/RNBQ1RK1 w - - 6 5",
    );
}

// 17. Queen-side castling (`O-O-O`) is read for White and for Black: the king goes to the c-file
//     and the rook to the d-file.
#[test]
fn queen_side_castling_is_read_for_both_colors() {
    let text = format!("[FEN \"{CASTLING_BOTH_SIDES}\"]\n\n1. O-O-O O-O-O *\n");
    assert_reads(
        &text,
        CASTLING_BOTH_SIDES,
        &["e1c1", "e8c8"],
        "2kr3r/pppppppp/8/8/8/8/PPPPPPPP/2KR3R w - - 2 2",
    );
}

// 18. When a side can castle on both sides, `O-O` is the king side and `O-O-O` the queen side.
#[test]
fn the_two_castling_moves_are_told_apart() {
    let text = format!("[FEN \"{CASTLING_BOTH_SIDES}\"]\n\n1. O-O O-O-O *\n");
    assert_reads(
        &text,
        CASTLING_BOTH_SIDES,
        &["e1g1", "e8c8"],
        "2kr3r/pppppppp/8/8/8/8/PPPPPPPP/R4RK1 w - - 2 2",
    );
    let text = format!("[FEN \"{CASTLING_BOTH_SIDES}\"]\n\n1. O-O-O O-O *\n");
    assert_reads(
        &text,
        CASTLING_BOTH_SIDES,
        &["e1c1", "e8g8"],
        "r4rk1/pppppppp/8/8/8/8/PPPPPPPP/2KR3R w - - 2 2",
    );
}

// 19. A promotion is read with the piece it names: queen, rook, bishop and knight.
#[test]
fn promotions_to_every_piece_are_read() {
    for (letter, uci) in [
        ("Q", "a7a8q"),
        ("R", "a7a8r"),
        ("B", "a7a8b"),
        ("N", "a7a8n"),
    ] {
        let text = format!("[FEN \"{WHITE_PAWN_ON_A7}\"]\n\n1. a8={letter} *\n");
        let end = format!("{letter}3k3/8/8/8/8/8/8/4K3 b - - 0 1");
        assert_reads(&text, WHITE_PAWN_ON_A7, &[uci], &end);
    }
}

// 20. A black pawn promotes on rank 1.
#[test]
fn a_black_promotion_is_read() {
    let text = format!("[FEN \"{BLACK_PAWN_ON_A2}\"]\n\n1... a1=R+ *\n");
    assert_reads(
        &text,
        BLACK_PAWN_ON_A2,
        &["a2a1r"],
        "4k3/8/8/8/8/8/8/r3K3 w - - 0 2",
    );
}

// 21. A promotion with a capture (`dxe8=N`) is read with the piece it names, and is not mixed up
//     with the same pawn's promotion straight ahead (`d8=Q`).
#[test]
fn promotions_with_a_capture_are_read() {
    for (letter, uci) in [
        ("Q", "d7e8q"),
        ("R", "d7e8r"),
        ("B", "d7e8b"),
        ("N", "d7e8n"),
    ] {
        let text = format!("[FEN \"{WHITE_PAWN_ON_D7_KNIGHT_ON_E8}\"]\n\n1. dxe8={letter} *\n");
        let end = format!("4{letter}3/8/8/8/8/8/k7/4K3 b - - 0 1");
        assert_reads(&text, WHITE_PAWN_ON_D7_KNIGHT_ON_E8, &[uci], &end);
    }
    let text = format!("[FEN \"{WHITE_PAWN_ON_D7_KNIGHT_ON_E8}\"]\n\n1. d8=Q *\n");
    assert_reads(
        &text,
        WHITE_PAWN_ON_D7_KNIGHT_ON_E8,
        &["d7d8q"],
        "3Qn3/8/8/8/8/8/k7/4K3 b - - 0 1",
    );
}

// 22. En passant is written as a normal pawn capture (`exd6`) and read as en passant: the pawn
//     that was passed is gone afterwards. For White and for Black.
#[test]
fn en_passant_is_read_for_both_colors() {
    assert_reads(
        "1. e4 a6 2. e5 d5 3. exd6 *\n",
        START_FEN,
        &["e2e4", "a7a6", "e4e5", "d7d5", "e5d6"],
        "rnbqkbnr/1pp1pppp/p2P4/8/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 3",
    );
    assert_reads(
        "1. a3 d5 2. a4 d4 3. e4 dxe3 *\n",
        START_FEN,
        &["a2a3", "d7d5", "a3a4", "d5d4", "e2e4", "d4e3"],
        "rnbqkbnr/ppp1pppp/8/8/P7/4p3/1PPP1PPP/RNBQKBNR w KQkq - 0 4",
    );
}

// 23. A move that names the file of its piece (`Nge2`, `Nce2`) is the move of the piece on that
//     file.
#[test]
fn a_move_that_names_the_file_is_read() {
    assert_reads(
        "1. e4 e5 2. Nc3 Nc6 3. Nge2 *\n",
        START_FEN,
        &["e2e4", "e7e5", "b1c3", "b8c6", "g1e2"],
        "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/2N5/PPPPNPPP/R1BQKB1R b KQkq - 3 3",
    );
    assert_reads(
        "1. e4 e5 2. Nc3 Nc6 3. Nce2 *\n",
        START_FEN,
        &["e2e4", "e7e5", "b1c3", "b8c6", "c3e2"],
        "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/8/PPPPNPPP/R1BQKBNR b KQkq - 3 3",
    );
}

// 24. A move that names the rank of its piece (`R1a3`, `R5a3`) is the move of the piece on that
//     rank.
#[test]
fn a_move_that_names_the_rank_is_read() {
    let text = format!("[FEN \"{TWO_ROOKS_ON_THE_A_FILE}\"]\n\n1. R1a3 *\n");
    assert_reads(
        &text,
        TWO_ROOKS_ON_THE_A_FILE,
        &["a1a3"],
        "4k3/8/8/R7/8/R7/8/4K3 b - - 1 1",
    );
    let text = format!("[FEN \"{TWO_ROOKS_ON_THE_A_FILE}\"]\n\n1. R5a3 *\n");
    assert_reads(
        &text,
        TWO_ROOKS_ON_THE_A_FILE,
        &["a5a3"],
        "4k3/8/8/8/8/R7/8/R3K3 b - - 1 1",
    );
}

// 25. A move that names both the file and the rank of its piece (`Qh4e1`) is the move of the
//     piece on that square.
#[test]
fn a_move_that_names_the_file_and_the_rank_is_read() {
    let text = format!("[FEN \"{THREE_QUEENS}\"]\n\n1. Qh4e1 *\n");
    assert_reads(
        &text,
        THREE_QUEENS,
        &["h4e1"],
        "1k6/8/8/8/4Q3/8/8/K3Q2Q b - - 1 1",
    );
}

// 26. A check mark `+` or a mate mark `#` after a move is accepted.
#[test]
fn check_and_mate_marks_are_accepted() {
    assert_reads(
        "1. e4 d5 2. Bb5+ c6 *\n",
        START_FEN,
        &["e2e4", "d7d5", "f1b5", "c7c6"],
        "rnbqkbnr/pp2pppp/2p5/1B1p4/4P3/8/PPPP1PPP/RNBQK1NR w KQkq - 0 3",
    );
    assert_reads(
        "1. e4 e5 2. Bc4 Nc6 3. Qh5 Nf6 4. Qxf7# 1-0\n",
        START_FEN,
        &["e2e4", "e7e5", "f1c4", "b8c6", "d1h5", "g8f6", "h5f7"],
        "r1bqkb1r/pppp1Qpp/2n2n2/4p3/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 0 4",
    );
}

// 27. The marks are not checked: a `+` or `#` on a move that gives no check, and no mark on a
//     move that gives check, are both accepted.
#[test]
fn check_and_mate_marks_are_not_checked() {
    assert_reads(
        "1. e4+ e5# 2. Nf3+ Nc6# *\n",
        START_FEN,
        &FOUR_MOVES,
        AFTER_FOUR_MOVES,
    );
    assert_reads(
        "1. e4 d5 2. Bb5 c6 *\n",
        START_FEN,
        &["e2e4", "d7d5", "f1b5", "c7c6"],
        "rnbqkbnr/pp2pppp/2p5/1B1p4/4P3/8/PPPP1PPP/RNBQK1NR w KQkq - 0 3",
    );
}

// 28. Two knights could reach the square, but one is pinned to its king, so only one of them can
//     legally move there: the move without a file or rank is read as the move of that knight.
//     For White (pinned by a rook) and for Black (pinned by a bishop).
#[test]
fn a_move_only_one_piece_can_legally_make_is_read() {
    let text = format!("[FEN \"{WHITE_KNIGHT_PINNED}\"]\n\n1. Nc3 *\n");
    assert_reads(
        &text,
        WHITE_KNIGHT_PINNED,
        &["b1c3"],
        "4r1k1/8/8/8/8/2N5/4N3/4K3 b - - 1 1",
    );
    let text = format!("[FEN \"{BLACK_KNIGHT_PINNED}\"]\n\n1... Nf6 *\n");
    assert_reads(
        &text,
        BLACK_KNIGHT_PINNED,
        &["g8f6"],
        "4k3/3n4/5n2/1B6/8/8/8/4K3 w - - 1 2",
    );
}

// 29. Several games in one text come back as that many openings, in the order of the text, each
//     with its own moves.
#[test]
fn several_games_come_back_in_order() {
    let text = "[Event \"one\"]\n\
                \n\
                1. e4 e5 2. Nf3 Nc6 1-0\n\
                \n\
                [Event \"two\"]\n\
                \n\
                1. d4 d5 2. c4 e6 1/2-1/2\n\
                \n\
                [Event \"three\"]\n\
                \n\
                1. c4 0-1\n\
                \n\
                [Event \"four\"]\n\
                \n\
                1. e4 e5 2. Nf3 Nc6 *\n";
    let openings = read_n(text, 4);
    assert_opening(&openings[0], START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
    assert_opening(
        &openings[1],
        START_FEN,
        &["d2d4", "d7d5", "c2c4", "e7e6"],
        "rnbqkbnr/ppp2ppp/4p3/3p4/2PP4/8/PP2PPPP/RNBQKBNR w KQkq - 0 3",
    );
    assert_opening(
        &openings[2],
        START_FEN,
        &["c2c4"],
        "rnbqkbnr/pppppppp/8/8/2P5/8/PP1PPPPP/RNBQKBNR b KQkq - 0 1",
    );
    assert_opening(&openings[3], START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
}

// 30. A game with tags and only a result is an opening with no moves, from the start position.
#[test]
fn a_game_with_tags_and_only_a_result_has_no_moves() {
    for text in [
        "[Event \"?\"]\n\n*\n",
        "[Event \"?\"]\n[Result \"1-0\"]\n\n1-0\n",
    ] {
        let openings = read_n(text, 1);
        assert!(openings[0].moves().is_empty(), "moves read from:\n{text}");
        assert_eq!(openings[0].start().to_fen(), START_FEN);
    }
}

// 31. A game with tags and nothing after them, not even a result, is an opening with no moves.
#[test]
fn a_game_with_only_tags_has_no_moves() {
    for text in [
        "[Event \"?\"]",
        "[Event \"?\"]\n[Site \"?\"]\n",
        "[Event \"?\"]\n\n\n",
    ] {
        let openings = read_n(text, 1);
        assert!(openings[0].moves().is_empty(), "moves read from:\n{text}");
        assert_eq!(openings[0].start().to_fen(), START_FEN);
    }
}

// 32. A game with a `[FEN]` tag and no moves is an opening with no moves that starts from the
//     tag's position.
#[test]
fn a_game_with_a_fen_tag_and_no_moves_starts_from_the_tags_position() {
    let text = format!("[Event \"?\"]\n[FEN \"{THREE_QUEENS}\"]\n\n*\n");
    let openings = read_n(&text, 1);
    assert!(openings[0].moves().is_empty());
    assert_eq!(openings[0].start().to_fen(), THREE_QUEENS);
}

// 33. A game without moves between games with moves keeps its place: three games are three
//     openings, the second one empty.
#[test]
fn a_game_without_moves_between_other_games_keeps_its_place() {
    let text = "[Event \"one\"]\n\
                \n\
                1. e4 e5 2. Nf3 Nc6 1-0\n\
                \n\
                [Event \"two\"]\n\
                \n\
                *\n\
                \n\
                [Event \"three\"]\n\
                \n\
                1. d4 *\n";
    let openings = read_n(text, 3);
    assert_opening(&openings[0], START_FEN, &FOUR_MOVES, AFTER_FOUR_MOVES);
    assert!(openings[1].moves().is_empty());
    assert_eq!(openings[1].start().to_fen(), START_FEN);
    assert_moves(&openings[2], START_FEN, &["d2d4"]);
}

// 34. Two games exactly as they are in the real book (`\r\n` line endings, 8 tag lines, moves
//     wrapped after a move number, a check mark, castling) are two openings of 16 moves.
#[test]
fn a_sample_of_the_real_book_is_read() {
    let openings = read_n(&with_crlf(BOOK_SAMPLE), 2);
    assert_opening(
        &openings[0],
        START_FEN,
        &BOOK_SAMPLE_FIRST,
        AFTER_BOOK_SAMPLE_FIRST,
    );
    assert_opening(
        &openings[1],
        START_FEN,
        &BOOK_SAMPLE_SECOND,
        AFTER_BOOK_SAMPLE_SECOND,
    );
}

// 35. The same sample with `\n` line endings gives the same two openings.
#[test]
fn a_sample_of_the_real_book_is_read_with_lf_line_endings() {
    let openings = read_n(BOOK_SAMPLE, 2);
    assert_opening(
        &openings[0],
        START_FEN,
        &BOOK_SAMPLE_FIRST,
        AFTER_BOOK_SAMPLE_FIRST,
    );
    assert_opening(
        &openings[1],
        START_FEN,
        &BOOK_SAMPLE_SECOND,
        AFTER_BOOK_SAMPLE_SECOND,
    );
}

// 36. A move that is not legal in its position is an error that names the move: a king step of
//     two squares, a pawn move no pawn can make, a capture with nothing to capture, castling
//     through a piece, a move of the side that is not to move.
#[test]
fn a_move_that_is_not_legal_is_an_error() {
    for (text, token) in [
        ("1. e4 e5 2. Ke3 *\n", "Ke3"),
        ("1. e5 *\n", "e5"),
        ("1. e4 e5 2. exd5 *\n", "exd5"),
        ("1. Nf3 Nf6 2. O-O *\n", "O-O"),
        ("1. e4 Nf3 *\n", "Nf3"),
    ] {
        let error = read_error(text);
        assert_eq!(error.opening(), 1, "wrong game number for:\n{text}");
        assert!(
            error.to_string().contains(token),
            "`{error}` does not name `{token}`"
        );
    }
}

// 37. A move of a pinned piece is not legal, so when no other piece can make it, it is an error.
#[test]
fn a_move_of_a_pinned_piece_is_an_error() {
    let text = format!("[FEN \"{ONLY_KNIGHT_PINNED}\"]\n\n1. Nc3 *\n");
    let error = read_error(&text);
    assert_eq!(error.opening(), 1);
    assert!(
        error.to_string().contains("Nc3"),
        "`{error}` does not name `Nc3`"
    );
}

// 38. A move that more than one piece can legally make, written without the file or rank that
//     would tell them apart, is an error that names the move.
#[test]
fn a_move_more_than_one_piece_can_make_is_an_error() {
    let two_knights = "1. e4 e5 2. Nc3 Nc6 3. Ne2 *\n".to_string();
    let two_rooks = format!("[FEN \"{TWO_ROOKS_ON_THE_A_FILE}\"]\n\n1. Ra3 *\n");
    // two of the three queens are on the h-file, and two are on rank 4
    let file_is_not_enough = format!("[FEN \"{THREE_QUEENS}\"]\n\n1. Qhe1 *\n");
    let rank_is_not_enough = format!("[FEN \"{THREE_QUEENS}\"]\n\n1. Q4e1 *\n");
    for (text, token) in [
        (two_knights, "Ne2"),
        (two_rooks, "Ra3"),
        (file_is_not_enough, "Qhe1"),
        (rank_is_not_enough, "Q4e1"),
    ] {
        let error = read_error(&text);
        assert_eq!(error.opening(), 1, "wrong game number for:\n{text}");
        assert!(
            error.to_string().contains(token),
            "`{error}` does not name `{token}`"
        );
    }
}

// 39. A token that is not a move number, a move or a result is an error that names the token.
#[test]
fn a_token_that_is_not_move_text_is_an_error() {
    for (text, token) in [
        ("1. e4 hello *\n", "hello"),
        ("1. e4 e5 2. Zz9 *\n", "Zz9"),
        ("hello\n", "hello"),
    ] {
        let error = read_error(text);
        assert_eq!(error.opening(), 1, "wrong game number for:\n{text}");
        assert!(
            error.to_string().contains(token),
            "`{error}` does not name `{token}`"
        );
    }
}

// 40. A comment in braces is not supported: text with one is an error, the comment is not
//     skipped.
#[test]
fn a_comment_in_braces_is_an_error() {
    for text in [
        "1. e4 {best by test} e5 2. Nf3 Nc6 *\n",
        "1. e4 e5 2. Nf3 Nc6 {book} *\n",
        "{before the game} 1. e4 e5 *\n",
    ] {
        assert_eq!(read_error(text).opening(), 1, "for the text:\n{text}");
    }
}

// 41. A comment from `;` to the end of the line is not supported: text with one is an error.
#[test]
fn a_comment_to_the_end_of_the_line_is_an_error() {
    for text in [
        "1. e4 e5 ; the open game\n2. Nf3 Nc6 *\n",
        "; the open game\n1. e4 e5 2. Nf3 Nc6 *\n",
    ] {
        assert_eq!(read_error(text).opening(), 1, "for the text:\n{text}");
    }
}

// 42. A side line in round brackets is not supported: text with one is an error.
#[test]
fn a_side_line_is_an_error() {
    for text in [
        "1. e4 (1. d4 d5) e5 2. Nf3 Nc6 *\n",
        "1. e4 e5 2. Nf3 Nc6 ( 2... Nf6 ) *\n",
    ] {
        assert_eq!(read_error(text).opening(), 1, "for the text:\n{text}");
    }
}

// 43. A `$1`-style mark is not supported: text with one is an error.
#[test]
fn a_dollar_mark_is_an_error() {
    for text in ["1. e4 $1 e5 2. Nf3 Nc6 *\n", "1. e4 e5 2. Nf3 Nc6 $14 *\n"] {
        assert_eq!(read_error(text).opening(), 1, "for the text:\n{text}");
    }
}

// 44. A `[FEN "..."]` tag whose value is not a valid position is an error: text that is not a
//     FEN, a board with a rank missing, and a board without a black king.
#[test]
fn a_fen_tag_that_is_not_a_position_is_an_error() {
    for fen in [
        "this is not a position",
        "",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1",
        "8/8/8/8/8/8/8/4K3 w - - 0 1",
    ] {
        let text = format!("[Event \"?\"]\n[FEN \"{fen}\"]\n\n*\n");
        assert_eq!(read_error(&text).opening(), 1, "for the FEN `{fen}`");
    }
}

// 45. The error says which game is wrong, counted from 1: a problem in the third game gives 3,
//     although the first two games are fine. The text of the error starts with `opening 3: `.
#[test]
fn the_error_says_which_game_is_wrong() {
    for (third_game, token) in [
        ("1. e4 e5 2. Ke3 *", "Ke3"),
        ("1. e4 e5 2. Nc3 Nc6 3. Ne2 *", "Ne2"),
        ("1. e4 hello *", "hello"),
    ] {
        let text = format!(
            "[Event \"one\"]\n\n1. e4 e5 2. Nf3 Nc6 1-0\n\n\
             [Event \"two\"]\n\n1. d4 d5 0-1\n\n\
             [Event \"three\"]\n\n{third_game}\n\n\
             [Event \"four\"]\n\n1. c4 *\n"
        );
        let error = read_error(&text);
        assert_eq!(error.opening(), 3, "wrong game number for:\n{text}");
        let message = error.to_string();
        assert!(
            message.starts_with("opening 3: "),
            "`{message}` does not start with `opening 3: `"
        );
        assert!(
            message.contains(token),
            "`{message}` does not name `{token}`"
        );
    }
}

// 46. The game number of the error counts games without moves too, and is right for the other
//     kinds of error: a bad `[FEN]` tag in the second game gives 2, a comment in the second game
//     gives 2, and a problem in the first game gives 1 although the games after it are fine.
#[test]
fn the_error_counts_every_game_before_the_wrong_one() {
    let bad_fen_in_second = "[Event \"one\"]\n\n*\n\n\
                             [Event \"two\"]\n[FEN \"not a position\"]\n\n1. e4 *\n";
    assert_eq!(read_error(bad_fen_in_second).opening(), 2);

    let comment_in_second = "1. e4 e5 1-0\n\n1. d4 {a comment} d5 0-1\n\n1. c4 *\n";
    assert_eq!(read_error(comment_in_second).opening(), 2);

    let bad_move_in_first = "1. e4 e5 2. Ke3 1-0\n\n1. d4 d5 0-1\n\n1. c4 *\n";
    assert_eq!(read_error(bad_move_in_first).opening(), 1);
}

// 47. The whole downloaded book: exactly 34,700 openings, each from the normal start position,
//     each with exactly 16 moves, and every move a legal move of the position it is played in.
#[test]
#[ignore = "needs the downloaded opening book: openings/8moves_v3.pgn"]
fn the_downloaded_book_is_read_completely() {
    let text = std::fs::read_to_string(BOOK_PATH)
        .unwrap_or_else(|error| panic!("cannot read the opening book {BOOK_PATH}: {error}"));
    let openings = match PgnReader::new().read(&text) {
        Ok(openings) => openings,
        Err(error) => panic!("reading the book failed with `{error}`"),
    };
    assert_eq!(openings.len(), BOOK_OPENINGS, "wrong number of openings");
    for (index, opening) in openings.iter().enumerate() {
        let name = format!("opening {} of the book", index + 1);
        assert_eq!(
            opening.start().to_fen(),
            START_FEN,
            "{name} does not start from the start position"
        );
        assert_eq!(
            opening.moves().len(),
            BOOK_OPENING_MOVES,
            "{name} has the wrong number of moves"
        );
        replay(opening, &name);
    }
}
