//! Reads openings from PGN text: games written as tag lines and moves in SAN (`Nf3`, `exd5`,
//! `O-O`).
//!
//! What is read: tag lines (`[Name "value"]`, of which only `FEN` is used), move numbers, SAN
//! moves and results. Comments, side lines and `$1`-style marks are not supported: they are
//! errors, not skipped.

use board::movegen::legal_moves;
use board::moves::{KING_CASTLE, Move, QUEEN_CASTLE};
use board::piece::PieceKind;
use board::position::{Position, START_FEN};
use board::square::square_from_name;

use crate::openings::{Opening, OpeningError, OpeningReader};

/// The tokens that end a game.
const RESULTS: [&str; 4] = ["1-0", "0-1", "1/2-1/2", "*"];

/// The opening reader for PGN text. Every game in the text is one opening.
#[derive(Clone, Copy, Debug, Default)]
pub struct PgnReader;

impl PgnReader {
    /// A PGN reader.
    pub fn new() -> PgnReader {
        PgnReader
    }
}

impl OpeningReader for PgnReader {
    /// Every game in `text` as an opening, in the order of the text. A game starts from the
    /// normal start position, or from its `FEN` tag when it has one.
    fn read(&self, text: &str) -> Result<Vec<Opening>, OpeningError> {
        let mut openings = Vec::new();
        // the game being read, if one is open, and how many games were started
        let mut game: Option<Game> = None;
        let mut number = 0;

        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                // a tag line after moves belongs to the next game
                if game.as_ref().is_some_and(|open| open.has_move_text) {
                    openings.extend(game.take().map(Game::into_opening));
                }
                let open = game.get_or_insert_with(|| new_game(&mut number));
                open.read_tag(line)
                    .map_err(|problem| OpeningError::new(number, &problem))?;
                continue;
            }
            for token in line.split_whitespace() {
                let open = game.get_or_insert_with(|| new_game(&mut number));
                open.has_move_text = true;
                if RESULTS.contains(&token) {
                    // the result ends the game
                    openings.extend(game.take().map(Game::into_opening));
                } else {
                    open.read_token(token)
                        .map_err(|problem| OpeningError::new(number, &problem))?;
                }
            }
        }
        // the last game may end without a result
        openings.extend(game.take().map(Game::into_opening));
        Ok(openings)
    }
}

/// A new game from the normal start position, counted in `number`.
fn new_game(number: &mut usize) -> Game {
    *number += 1;
    Game::new()
}

/// One game while it is being read.
struct Game {
    /// The position the game starts from.
    start: Position,
    /// The position after the moves read so far.
    position: Position,
    /// The moves read so far.
    moves: Vec<Move>,
    /// Whether anything after the tag lines was read: the next tag line then starts a new game.
    has_move_text: bool,
}

impl Game {
    /// A game from the normal start position, with nothing read yet.
    fn new() -> Game {
        let start = Position::from_fen(START_FEN).expect("the start position is a valid FEN");
        Game {
            position: start.clone(),
            start,
            moves: Vec::new(),
            has_move_text: false,
        }
    }

    /// Reads one tag line (`[Name "value"]`). A `FEN` tag sets the position the game starts
    /// from; every other tag is checked for its form and then ignored. The error says what is
    /// wrong.
    fn read_tag(&mut self, line: &str) -> Result<(), String> {
        let (name, value) = tag_parts(line).ok_or(format!("`{line}` is not a tag line"))?;
        if name == "FEN" {
            let start = Position::from_fen(value)
                .map_err(|error| format!("the FEN tag `{value}` is not a position ({error:?})"))?;
            self.position = start.clone();
            self.start = start;
        }
        Ok(())
    }

    /// Reads one token of the move text: a move number (skipped), or a move, which is played.
    /// The error says what is wrong with the token.
    fn read_token(&mut self, token: &str) -> Result<(), String> {
        let text = without_move_number(token);
        if text.is_empty() {
            // the token was only a move number
            return Ok(());
        }
        let mv = find_move(&mut self.position, text)?;
        self.position.make_move(mv);
        self.moves.push(mv);
        Ok(())
    }

    /// The game as an opening: its start position and its moves.
    fn into_opening(self) -> Opening {
        Opening::new(self.start, self.moves)
    }
}

/// The name and the value of a tag line `[Name "value"]`, or `None` when `line` is not one.
fn tag_parts(line: &str) -> Option<(&str, &str)> {
    let inside = line.strip_prefix('[')?.strip_suffix(']')?;
    let (name, rest) = inside.split_once(char::is_whitespace)?;
    let value = rest.trim().strip_prefix('"')?.strip_suffix('"')?;
    Some((name, value))
}

/// `token` without a move number in front of it: `12.` and `3...` give nothing, `1.e4` gives
/// `e4`, and a token without a move number is given back whole.
fn without_move_number(token: &str) -> &str {
    let after_digits = token.trim_start_matches(|c: char| c.is_ascii_digit());
    if after_digits.len() < token.len() && after_digits.starts_with('.') {
        after_digits.trim_start_matches('.')
    } else {
        token
    }
}

/// What a SAN move says.
enum San {
    /// Castling, with its move flag (king side or queen side).
    Castle(u8),
    /// Any other move.
    Normal(SanMove),
}

/// What a SAN move other than castling says.
struct SanMove {
    /// The piece that moves, as its uppercase letter (`P` for a pawn).
    piece: char,
    /// The file it comes from (0 = a), when the move names it.
    from_file: Option<u8>,
    /// The rank it comes from (0 = rank 1), when the move names it.
    from_rank: Option<u8>,
    /// The square it goes to.
    to: u8,
    /// The piece a pawn promotes to, when the move names one.
    promotion: Option<PieceKind>,
}

/// The legal move of `pos` that the SAN `token` means. The error says what is wrong: the token
/// is not a move, no legal move matches it, or more than one does.
fn find_move(pos: &mut Position, token: &str) -> Result<Move, String> {
    // check and mate marks are accepted and not checked
    let san =
        parse_san(token.trim_end_matches(['+', '#'])).ok_or(format!("`{token}` is not a move"))?;
    let legal = legal_moves(pos);
    let mut matching = legal
        .as_slice()
        .iter()
        .copied()
        .filter(|&mv| is_the_move(pos, mv, &san));
    match (matching.next(), matching.next()) {
        (Some(mv), None) => Ok(mv),
        (None, _) => Err(format!("`{token}` is not a legal move here")),
        (Some(_), Some(_)) => Err(format!("`{token}` can be more than one move here")),
    }
}

/// What the SAN text `san` (without check or mate marks) says, or `None` when it is not SAN.
fn parse_san(san: &str) -> Option<San> {
    match san {
        "O-O" => return Some(San::Castle(KING_CASTLE)),
        "O-O-O" => return Some(San::Castle(QUEEN_CASTLE)),
        _ => {}
    }
    // a promotion ends with `=` and the new piece
    let (body, promotion) = match san.split_once('=') {
        Some((body, letter)) => (body, Some(promotion_kind(letter)?)),
        None => (san, None),
    };
    // the capture mark says nothing the squares do not say
    let mut chars: Vec<char> = body.chars().filter(|&c| c != 'x').collect();
    let piece = match chars.first() {
        Some('N' | 'B' | 'R' | 'Q' | 'K') => chars.remove(0),
        _ => 'P',
    };
    // what is left: the from file and rank when named, then the to square
    if chars.len() < 2 {
        return None;
    }
    let (from, to) = chars.split_at(chars.len() - 2);
    let to = square_from_name(&to.iter().collect::<String>())?;
    let mut from_file = None;
    let mut from_rank = None;
    for &c in from {
        match c {
            'a'..='h' if from_file.is_none() => from_file = Some(c as u8 - b'a'),
            '1'..='8' if from_rank.is_none() => from_rank = Some(c as u8 - b'1'),
            _ => return None,
        }
    }
    Some(San::Normal(SanMove {
        piece,
        from_file,
        from_rank,
        to,
        promotion,
    }))
}

/// The piece named by a promotion letter (`Q`, `R`, `B`, `N`), or `None` for anything else.
fn promotion_kind(letter: &str) -> Option<PieceKind> {
    match letter {
        "Q" => Some(PieceKind::Queen),
        "R" => Some(PieceKind::Rook),
        "B" => Some(PieceKind::Bishop),
        "N" => Some(PieceKind::Knight),
        _ => None,
    }
}

/// Whether `mv`, a legal move of `pos`, is a move that `san` describes.
fn is_the_move(pos: &Position, mv: Move, san: &San) -> bool {
    let is_castling = mv.flag() == KING_CASTLE || mv.flag() == QUEEN_CASTLE;
    match san {
        San::Castle(flag) => mv.flag() == *flag,
        San::Normal(said) => {
            !is_castling
                && mv.to() == said.to
                && mv.promotion() == said.promotion
                && pos
                    .piece_at(mv.from())
                    .is_some_and(|piece| piece.to_fen_char().to_ascii_uppercase() == said.piece)
                && said.from_file.is_none_or(|file| mv.from() % 8 == file)
                && said.from_rank.is_none_or(|rank| mv.from() / 8 == rank)
        }
    }
}
