//! The commands that need no search: `uci`, `ucinewgame`, `position` and `setoption`. Each one
//! gets its arguments already parsed (`parse.rs`), asks the engine or changes the session's
//! state, and writes its answer. They run only while the engine is idle (with the session, not
//! with a search thread).

use std::io::{self, Write};

use board::movegen::legal_moves;
use board::position::{Position, START_FEN};
use engine_api::OptionValue;

use crate::parse::{PositionStart, option_value};
use crate::session::Session;
use crate::text::{option_line, stop_search_flag_option};
use crate::{AUTHOR, NAME};

/// One method per command.
impl<'output, 'engine, W: Write> Session<'output, 'engine, W> {
    /// `uci`: the program's and the engine's name, the author, the engine's settings and
    /// `stop_search_flag` as `option` lines, then `uciok`.
    pub(crate) fn uci(&mut self) -> io::Result<()> {
        // look at the engine (borrowed out of the Option); if a search has it, answer nothing
        let Some(engine) = self.idle_engine.as_deref() else {
            return Ok(());
        };
        // e.g. "id name Chess Engine (random)"
        writeln!(self.output, "id name {NAME} ({})", engine.name())?;
        writeln!(self.output, "id author {AUTHOR}")?;
        // one line per engine setting
        for option in engine.options() {
            writeln!(self.output, "{}", option_line(&option))?;
        }
        // then our own setting, stop_search_flag
        writeln!(self.output, "{}", option_line(&stop_search_flag_option()))?;
        // done
        writeln!(self.output, "uciok")
    }

    /// `ucinewgame`: back to the start position, and the engine forgets the old game.
    pub(crate) fn new_game(&mut self) {
        // if a search has the engine, do nothing
        let Some(engine) = self.idle_engine.as_deref_mut() else {
            return;
        };
        self.position = start_position();
        engine.new_game();
    }

    /// `position`: sets the session's position to the start position or to the FEN, then plays
    /// the moves (UCI text such as `e2e4` or `e7e8q`). A FEN that cannot be read keeps the old
    /// position; a move that is not legal keeps the moves before it and drops the rest. Both are
    /// reported with an `info string`.
    pub(crate) fn set_position(
        &mut self,
        start: PositionStart,
        moves: Vec<String>,
    ) -> io::Result<()> {
        // build the new position aside; a bad FEN keeps the old one
        let mut new_position = match start {
            PositionStart::StartPos => start_position(),
            PositionStart::Fen(fen) => match Position::from_fen(&fen) {
                Ok(position) => position,
                Err(error) => {
                    return writeln!(self.output, "info string invalid FEN {fen:?}: {error}");
                }
            },
        };
        // play the moves, like "e2e4" or "e7e8q"
        for move_text in moves {
            // find the legal move written this way; &mv copies it out of the list
            let legal_now = legal_moves(&mut new_position);
            let Some(&mv) = legal_now
                .as_slice()
                .iter()
                .find(|mv| mv.to_string() == move_text)
            else {
                writeln!(
                    self.output,
                    "info string {move_text} is not a legal move here: it and the moves after it are \
                     ignored"
                )?;
                break;
            };
            new_position.make_move(mv);
        }
        // keep the new position, with its history
        self.position = new_position;
        Ok(())
    }

    /// `setoption`: `stop_search_flag` is the UCI layer's own setting and is kept here; any other
    /// setting is checked against the engine's `options`, then passed to the engine's
    /// `set_option` under the engine's own spelling of the name. Names are matched in any case,
    /// as the UCI spec asks. An unknown name, or a value that does not fit the setting, changes
    /// nothing and is reported with an `info string`.
    pub(crate) fn set_option(&mut self, name: &str, value: &str) -> io::Result<()> {
        // if a search has the engine, do nothing
        let Some(engine) = self.idle_engine.as_deref_mut() else {
            return Ok(());
        };
        // find the setting: stop_search_flag is ours, the rest are the engine's
        let stop_search_option = stop_search_flag_option();
        // kept in a variable: `option` below points into this list
        let options = engine.options();
        let is_stop_search_option = stop_search_option.name.eq_ignore_ascii_case(name);
        let option = if is_stop_search_option {
            &stop_search_option
        } else {
            let Some(option) = options
                .iter()
                .find(|option| option.name.eq_ignore_ascii_case(name))
            else {
                return writeln!(
                    self.output,
                    "info string there is no option called {name:?}"
                );
            };
            option
        };
        // check the value fits the setting
        match option_value(&option.kind, value) {
            // on or off, and it's our own setting: keep it here
            Some(OptionValue::Check(on)) if is_stop_search_option => {
                self.commands_stop_search = on;
                Ok(())
            }
            // the engine's setting: pass it on under its own spelling
            Some(value) => {
                engine.set_option(&option.name, value);
                Ok(())
            }
            None => writeln!(
                self.output,
                "info string {value:?} is not a value for option {}",
                option.name
            ),
        }
    }
}

/// The standard start position.
pub(crate) fn start_position() -> Position {
    Position::from_fen(START_FEN).expect("the start FEN is valid")
}
