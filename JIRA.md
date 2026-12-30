# Jira breakdown

Conventions
- **Epic** = a topic from PLAN.md. Stable; never renamed mid-project.
- **Story** = one PR. Has a "Done when" that is a test or a measurement. No story for engine internals we cannot test.
- **Subtask** = one commit. Only the commits visible now; extra commits go in CHANGELOG.md, not Jira.
- **Bug** = separate issue type, linked to its epic, closed only when a regression test passes.
- Story points are rough: 1 = an evening, 3 = a few days, 5 = a week.

The sections below are in the order of work (re-ordered 2026-12-15). The epic labels (E1, E2, ...) are names: they stay with their epics, so they are no longer in numeric order.

New stories have no Jira key yet. They carry a local id (B1, S1, ...) until the issue is created.

## Order of work

| # | Epic | Why here |
|---|---|---|
| 1 | E1 – Project setup and tooling | |
| 2 | E2 – Board and move generation | |
| 3 | E3 – Engine API, UCI, Lichess | |
| 4 | E4 – Engine A: goal-oriented search (first version and alpha-beta) | the engine the benchmark is built around |
| 5 | E9 – Benchmark: matches between engine versions | before any new engine version: it says whether an update is better than the version before it |
| 6 | E6 – Engine B: self-teaching neural network | core subject; its self-play runs on the benchmark's game runner |
| 7 | E10 – SDLC loop for Engine A | core subject; improves the A\* search and its heuristic, judged by the benchmark |
| 8 | E5 – Parallelism | |
| 9 | E7 – Arena and Elo | what is left of the arena after E9 |
| 10 | E8 – Write-up and presentation | |

---

## E1 – Project setup and tooling

**CE-1 Toolchain installed** (1)
Done when: `cargo --version`, `python --version`, `stockfish` and `cutechess-cli` all run from a terminal.
- Install rustup + stable toolchain
- Install Python 3 + PyTorch + NumPy
- Download Stockfish and cutechess-cli, note paths in README

**CE-2 Workspace skeleton** (1)
Done when: `cargo test` passes on a workspace containing the `board` crate, git has a first commit. Other crates (engine-api, engine-ab, engine-nn, uci, arena, selfplay) are added when their epic starts.
- `git init`, `.gitignore`, README stub
- `Cargo.toml` workspace with an empty `board` crate

**CE-3 Rust basics done** (3)
Done when: Rust Book chapters 1–10 read; a small scratch program using structs, enums, traits, `u64` bit ops, and a unit test compiles.
- Read chapters 1–5
- Read chapters 6–10
- Scratch program + test

---

## E2 – Board and move generation

**CE-4 Board interface and library adapter** (3) — *closed, superseded*
Closed 2026-09-29 without an adapter: move generation is our own (PLAN.md §2), so there is no library to hide. The types, the `Position` API and the FEN round-trip test were built in CE-7; `legal_moves()` and perft are in CE-8.
Original done when: the `board` crate exposes our own `Position`, `Move`, `legal_moves()`, `make()/unmake()`, piece bitboards, and `hash()`; nothing outside the crate can see the underlying library; perft to depth 4 matches reference numbers through our interface.
- Define `Square`, `Piece`, `Color`, `Move` (u16 encoding) types
- Define the `Position` API
- Adapter over the library
- FEN parse/print round-trip test (creates `board/tests/`, the first integration test)
- Perft test (start position depth 1–4)

**CE-5 Bitboard core** (3)
Done when: `Bitboard(u64)` type with set/clear/test/iterate/print, file/rank/diagonal masks, king/knight/pawn attack tables; all covered by unit tests.
- `Bitboard` type and bit iteration
- Bitwise operators for `Bitboard`: `&`, `|`, `^`, `!`, `&=`, `|=`, `^=`, `<<`, `>>`
- Precomputed masks
- King and knight tables
- Pawn attack and push tables

**CE-6 Sliding attacks** (5)
Done when: rook/bishop/queen attacks from ray-walking and from magic bitboards agree on 10,000 random occupancies.
- Ray-walking attacks
- Magic number generation
- Magic attack tables
- Cross-test ray vs magic

**CE-7 Own position, make/unmake, pseudo-legal moves** (5)
Done when: FEN round-trips; make followed by unmake restores the position and hash exactly on 10,000 random move sequences.
- `Position` with 12 bitboards + state
- Zobrist hashing
- Pseudo-legal move generation incl. castling, en passant, promotions
- Make/unmake with undo record
- Round-trip test

**Bug CE-256 FEN handling like Stockfish** — *branch `CE-256-align-fen-with-stockfish`, merged before CE-8*
Done when: `from_fen` accepts and cleans up the same positions as Stockfish's `Position::set`, and every FEN that used to crash or corrupt the position has a regression test. `from_fen` rejects more than 8 pawns, more pieces than promotions explain, a king the side to move could capture, and counters out of range; it drops castling rights without their king and rook, and en passant squares without a legal en passant capture (`make_move` follows the same en passant rule after a double push, so the same position always has the same hash and repetitions count correctly). Before the fix, such FENs panicked (en passant with no pawn, a captured king, a 256-move list overflow, counter overflow) or silently corrupted the position (en passant onto an occupied square).

**CE-8 Legality and perft gate** (5)
Done when: perft matches on all reference positions (start, Kiwipete, positions 3–6) to depth 5; move lists equal the `chess` crate oracle (a dev-dependency, used only in tests) on 10,000 random positions; nodes/second recorded in the PR description (copied into CHANGELOG when it starts in CE-12).
- Legal filter (king-attacked check)
- Perft with divide output
- Reference position tests
- Oracle comparison test

**CE-257 Game-over rules** (3)
Done when: tests on hand-picked positions and move sequences detect checkmate, stalemate, the 50-move rule, threefold repetition and insufficient material, all as queries on `Position`.
- `in_check`, checkmate and stalemate (built on CE-8's legal moves)
- 50-move rule (from `halfmove_clock`)
- Hash history in `Position` and threefold repetition (the en passant rule it relies on is done in the FEN bug fix CE-256: a position whose only en passant captures are illegal has the same hash as without the square): the start position counts as the first occurrence, then every position reached by a move; anything before the start position is unknown and never counted
- Insufficient material

---

## E3 – Engine API, UCI, Lichess

**CE-9 Engine trait and random engine** (1)
Done when: `Engine` trait exists; a random-move engine implements it; a test plays it against itself to game end without panicking.
- `Engine` trait: `set_limits(limits)`, `get_moves(pos, n, limits)`, `get_eval(pos)`; the engine keeps no game, the caller passes the position (its history shows repetitions); stopping a running search is decided in CE-10
- `SearchLimits` (depth, nodes, time); the default, used by every engine when nobody gives limits, is 1 second per move
- Random engine (its own crate, `engine-random`) + self-play test

**CE-10 UCI binary** (3)
Done when: Cute Chess GUI can load the binary and play a full game; `uci`, `isready`, `ucinewgame`, `position`, `go` (depth/movetime/wtime/btime), `stop`, `quit` handled; `stop` interrupts a running search.
- stdin/stdout loop and command parsing
- Search on a worker thread with a stop flag: `Engine::run_flag()` hands out the engine's run flag (true = keep searching), the UCI loop sets it before a search and clears it on `stop`; a stopped search answers with its best moves so far. A thread reads stdin and the search thread reports, both into one channel; the message loop is the only writer. Commands during a search: `isready` is answered at once, `stop` lowers the flag, `quit` stops the search, writes its `bestmove` and exits; the others (`uci`, `ucinewgame`, `position`, `setoption`, `go`) wait in a queue and run in order after the search's `bestmove`, as common UCI engines do; with the UCI option `stop_search_flag` on (default off) such a command also stops the search first. `stop` with no search answers `info string no search is running`. No `go infinite` (it is a plain `go`), and the clock times stay read but unused: the engine searches with its configured limits — *decided 2026-09-30; changed 2026-12-04: commands wait in a queue instead of being dropped*
- `info` lines (depth, score, nodes, pv)
- Engine trait for the other UCI commands: `name()` (id name), `options()` / `set_option()` (setoption), `new_game()` (ucinewgame); the binary runs the engine named on its command line (`uci random`) — *added 2026-09-30, no Jira subtask yet*
- Manual GUI test documented in README

**CE-11 Lichess bot online** (1)
Done when: the random engine completes one rated or casual game on Lichess as a BOT account.
- Create BOT account and token
- Configure lichess-bot with the UCI binary
- Play one game, link it in README

*Not needed for E9: can be done at any time.*

---

## E4 – Engine A: goal-oriented search

The first version and alpha-beta stay here: the engine the benchmark (E9) is built around. The other stories moved on 2026-12-15: CE-14 to E9; CE-20 and CE-21 to E10; CE-16 to CE-19 to the parked list in E10. CE-15 was split: its `bench` is a subtask of B5 and its puzzle suite is B8, both in E9.

**CE-12 Material eval + minimax** (1)
Done when: fixed-depth search returns a legal move; a test proves depth-3 minimax finds a mate-in-1.
- `CHANGELOG.md` created with the one-line format
- Material evaluation
- Minimax with depth limit
- Mate-in-1 test

**CE-13 Alpha-beta** (1) — *the next step, before E9 (decided 2026-12-15)*
Done when: same best moves as minimax at fixed depth on 50 positions, with node count reduced (both numbers in CHANGELOG).
- Alpha-beta
- Equivalence test vs minimax

---

## E9 – Benchmark: matches between engine versions

Before any new engine version: a way to know whether an update is better than the version before it. Two engines play matches from parameters, every game is saved, and the results are kept per engine version. The same game runner later runs the self-play of Engine B (E6), so it must not depend on which engines play, or on UCI.

**The arena is done when** — *decided 2026-12-17*
1. An agent or a person runs the arena program and plays matches between engines: one command, no questions asked, an exit code that says whether it worked, errors on stderr.
2. The arena updates the engines' Elo from every rated game, as the games are played.
3. An agent or a person reads the information about the engines (names, ratings, history) from a file with a fixed, written-down format. Commands in the arena itself for this come later.
4. Every game is saved with its moves, result, reason and parameters (seed, opening, time, engine versions), so a match can be run again and the ratings can be computed again from the saved games as a check.
5. The arena keeps the clock: an engine that runs out of time loses. An engine that crashes, hangs or plays an illegal move loses its game and the match goes on; no engine processes are left behind. An interrupted match continues where it stopped.
6. A rating belongs to an engine version (B5), not to an engine name.

Later, not part of this epic: the arena as a server with a web page (live games, results, game archive, play an engine). The one thing to keep in mind until then: someone will want each move as it is played, not only the finished game.

**Rating rules** — *decided 2026-12-17*
- The rating updates as it goes (like chess.com), not once at the end of a match: the next opponent depends on the current rating.
- Anchors: Stockfish at fixed strengths (1320, 1620, ...). An anchor's rating never changes.
- Our engines start at 1000.
- Match types:

| Type | Input | Rated | What it is for |
|---|---|---|---|
| `rate` | one engine, and a limit of games (`rate ab 200`) | yes | plays the anchor nearest to the engine's current rating (starting at 1400, it plays 1320; from 1470 it plays 1620) until the rating settles or the limit is reached |
| `adjust` | to decide | to decide | placeholder: how it will be used is not decided yet (first idea: two of our own engines, no Stockfish, both ratings move) |
| `heu` | 6 games | no | is the engine worth a `rate` run |
| `1v1` | one game | no | for fun |

- Settled: the rating is within 30 Elo (up or down) of what it was 10 games ago. Both numbers are in the config.
- The opponent only changes between opening pairs: an opening is played with both colors against the same opponent.
- To decide: the size of one update (K), and the format of the file in point 3.
- To re-read against these rules when their turn comes: B6 (its rating table was "Elo from all games"), B7 (the ladder had the random engine at the bottom) and B9.

**CE-14 Engine A plays by depth and by time over UCI** (3) — *from E4, was "Iterative deepening and time control"*
Done when: `uci ab` runs Engine A; `go depth N` searches N half-moves; `go movetime` answers within 100 ms of its time (tested with `movetime 300` on 6 kinds of position, and with `movetime 150` move after move in one session); `stop` ends a running search with a legal `bestmove`.
- `ab` in the UCI binary's list of engines
- Stop-flag checks inside the search
- Time limit inside the search (how the search goes deeper under a time limit is decided in this story)
- Depth and time tests through the UCI binary
- Clock times (`go wtime/btime/winc/binc`): the benchmark plays games on a clock, so this is needed. The time for a move is `remaining / 10 − increment − 50 ms` (50 ms is the safety margin), so at least the increment stays on the clock after the move; zero when that is negative, with no special rule for a low clock. A timer thread in the UCI session lowers the run flag when that time is over — *decided 2026-12-15; was "only if the benchmark (B9) plays games on a clock"*

**B1 One game between two engines** (3)
Done when: the `arena` crate plays one game between any two `Engine`s from parameters (who is White, the limits per move, the start position or the opening moves) and returns the result with its reason; tests reach every ending: checkmate, stalemate, the 50-move rule, threefold repetition, insufficient material (the CE-257 rules), and an illegal or missing move, which loses the game.
- `arena` crate and the game parameters
- Arena contracts, each behind a trait so a part can be replaced without touching the others: `OpeningReader` (opening file text → openings), `EngineRegistry` (name → engine), `Store` (save games, read them back) — *added 2026-12-17*
- Config file `arena.toml` (TOML): parallel games, storage, rating function, opening file, the engines by name (each a UCI program, our own engines too: `uci.exe ab`), the match types (games, openings from the book or the start position, time) — *added 2026-12-17*
- Opening book `8moves_v3.pgn` (from the official-stockfish/books repository, not in git): downloaded again at launch when it is missing; a PGN reader for it; a random draw of openings per match type, each opening played with both colors (200 games = 100 openings) — *added 2026-12-17*
- Game loop on the `Engine` trait
  - *decided 2026-12-17:* the arena program plays child processes (UCI programs) only, through the adapter of B3, which is one `Engine`; engines that are Rust code in the same program are for tests and for the training of Engine B. The loop itself only knows the `Engine` trait.
  - *decided 2026-12-17:* before the first move the loop tells both engines a new game starts (`new_game`, UCI `ucinewgame`), and every position it passes carries the game's history, as a GUI does.
  - *decided 2026-12-18:* the loop plays two `Player`s (`name`, `new_game`, `next_move(pos)`, which waits for the player's move), not two engines: an engine plays through `EnginePlayer` (the engine and its limits), and a person can be another `Player` later (CE-33) without a change to the loop.
  - *decided 2026-12-18:* when several endings hold at once, this order counts: no legal move (checkmate or stalemate), threefold repetition, the 50-move rule, insufficient material.
  - *decided 2026-12-18:* the arena keeps the clock (added to B1): a game has an optional time control (time and increment for each side; none means a game without clocks). The time a player takes for a move comes off its clock, and the increment is added after a move that arrived in time. A clock below zero loses (`Timeout`), checked before the move is looked at; the margin after zero is 0. A time-out is a plain loss, also against a bare king. The player is told both clocks when it is asked (UCI `wtime btime winc binc`); `EnginePlayer` searches by its limits and does not use them, the UCI adapter (B3) passes them on. A player that never answers still hangs the game: B4.
  - *decided 2026-12-18:* the record of a game keeps its time control and one list of played moves, each with the move, the time it took (`used`, also in a game without clocks) and what its player's clock showed after it (`left`, none without clocks). The answer that ended a game without being played (late, illegal or missing) is not in the list. The PGN writer of B2 writes them as `[%emt]` and `[%clk]` comments and the time control as a header tag.
  - *decided 2026-12-18:* an illegal move loses at once, with no second try (what engine match tools do); a person's player (CE-33) asks again by itself before it answers.
  - *decided 2026-12-17:* each side has its own limits per move. Where they come from (a default in the config, an engine's own setting) is B10.
  - *decided 2026-12-17:* the names in a game come from `Engine::name()`.
  - *decided 2026-12-17:* an opening that already ends the game is an error, and the opening list is checked for them before any game.
  - *decided 2026-12-17:* when a game ends it is handed to the `Store`; the store that writes files (PGN) is B2.
- Result and reason
- Tests with the random engine and Engine A

**B2 Saved games** (1) — *split on 2026-12-20: was "Matches and saved match details"; the matches moved to B10*
Done when: a finished game is saved in a database file with its names, opening, time control, moves with their times, result and reason, and reads back equal to what was saved; the games are still there after the file is opened again; a file that is not a database, or a row that cannot be a game, is an error and not a crash.
- Saved format (decided in this story)
  - *decided 2026-12-20:* games are kept in a SQLite database file (crate `rusqlite` with SQLite built in: no install, no container), behind the `Store` contract. One table `games`, one row per game: `id`, `white`, `black`, `time_control` (one text, `120+1 120+1 0`: White's time and increment, Black's, the margin, in seconds; empty in a game without clocks), `start` (FEN), `opening` (its moves, `e2e4 e7e5`), `moves` (one text, one entry per played move: `e2e4 3.12 117.88` is the move, the seconds it took and the seconds left; entries separated by `, `), `result` (`1-0`, `0-1`, `1/2-1/2`) and `reason`. Times read back exactly as they were saved. The database carries a format number (1). PGN is an export from the database, not the storage. Not in the table yet: the match a game belongs to, the seed and the engine versions.
- SQLite store (`SqliteStore`): open or create the file, save a game, read all games back — *added 2026-12-20*

**B10 Matches and match totals** (3) — *split from B2 on 2026-12-20*
Done when: one command plays a match of N games between two engines from parameters (games, limits, openings, each opening with both colors) and saves it in the store of B2: every game with its moves, result, reason and parameters, and the match totals (wins, draws, losses, score); a saved match can be read back and gives the same totals. The Stockfish exe plays a full match against Engine A (we expect to lose) — *moved from B3 on 2026-12-20*.
- Match parameters and the opening list
  - *decided 2026-12-20:* the limits per move: a match type gives the default, and an engine's own setting in `[engines.NAME]` wins for that engine.
  - *decided 2026-12-20:* a book match type without a seed takes a new seed when the match starts, and the seed is saved with the match.
  - *decided 2026-12-20:* B3 (the UCI adapter) is done before B10, so that B10 ends with a command that plays a match.
  - *decided 2026-12-30:* the database of B2 gets a second table, `matches`, with one row per match, for the facts that are the same for all its games: the match type, the two engines, the planned number of games and the seed. Every row of `games` gets a `match_id` that points to its match, so all games of a match can be read together and each game by its own `id`. The format number goes from 1 to 2.
  - *decided 2026-12-30:* an engine can play a match against itself (self-play for training will).
  - *decided 2026-12-30:* a match runs as many games at the same time as `parallel_games` in the config says. Each running game has its own two engines; games are saved in the order they finish.
  - *decided 2026-12-30:* `EngineRegistry::make` gives a `Player`, not an `Engine`: every engine of the config is a UCI program, and its adapter is a `Player`. The `Engine` trait stays as it is.
  - *decided 2026-12-30:* a game whose engine is not ready (`GameError::NotReady`, or it does not start) is tried once more with newly started engines; when that fails too, the game is left out and the match goes on. Every try counts as a launch. Three failed launches in a row stop the match, and so do failed launches that are 10% or more of all launches, counted from the 30th launch on. A stopped match keeps its finished games, and the command reports the error and exits with a failure code.
  - *added 2026-12-30:* the command is `arena [--config FILE] MATCH_TYPE ENGINE_A ENGINE_B`. The limits per move are the optional settings `depth`, `nodes` and `move_seconds` of a match type or an engine. The database is `games.db` in the config's `storage` folder. A match in which no game could start exits with a failure code too.
  - *added 2026-12-30:* `play_game` only gives the record of its game; `play_match` saves it, so that all saving of a match is in one place.
- Match totals
  - *decided 2026-12-30:* the totals (wins, draws, losses, score) are counted from the match's games and not stored. A game's result is always by color (`1-0`, `0-1`, `1/2-1/2`); which engine won is looked up from the names of the game. In a match of an engine against itself the totals are by color.
- Read-back test
- *played 2026-12-30:* `heu ab stockfish` (Stockfish 19 at full strength, 2+1, 6 games from the book): +0 =0 -6 for `ab`, all by checkmate

**B3 External UCI engines as players** (3)
Done when: any UCI program plays as a `Player` through an adapter; our own `uci` binary driven through the adapter plays the same moves as the same engine called directly. (*moved 2026-12-20:* "the Stockfish exe plays a full match against Engine A" is in B10, where matches are.)
- Stockfish downloaded, its path noted in README
- Adapter: start the program, `uci` / `isready`, `setoption`, `position` + `go`, read `bestmove`
  - *decided 2026-12-20:* the adapter is a `Player` (`UciPlayer`), not an `Engine`: the clock only arrives at `Player::next_move`. The `Engine` trait stays as it is, and an engine that is Rust code still plays through `EnginePlayer`.
  - *decided 2026-12-20:* the game loop passes the game so far to `next_move`, next to the position: the opening's start position and every move since. The adapter sends them as `position fen <start> moves ...`, so the program sees repetitions. `Position` does not keep its moves.
  - *decided 2026-12-20:* a UCI engine plays under its name in `arena.toml`, not the program's `id name`.
  - *decided 2026-12-20:* the adapter's protocol part works on any reader and writer, so its tests script the program's answers in memory; a few tests start our real `uci` binary.
- A program that crashes, hangs or sends an illegal move loses the game
  - *decided 2026-12-20:* a program that does not answer during a game runs its own clock out: the adapter stops waiting when the mover's clock is at zero and gives no move, and the loop scores the loss. A game without clocks has no time-out.
  - *decided 2026-12-20:* before a game (starting the program, and the new game) each answer has a set time, 15 seconds (`READY_TIME`; from memory, match tools wait 15 to 35 seconds here). After it the program is ended.
  - *decided 2026-12-20:* a program that fails to give a move in a game loses that game. A program that fails before the game started (it does not start, or is not ready for the new game) gives no game: nothing is saved, and it is an error (`GameError::NotReady`). For this `Player::new_game` answers whether the player is ready.
  - *decided 2026-12-20:* a `bestmove` that is a move but not a legal one loses as `IllegalMove`; text that is no move at all, `(none)`, `0000` and a program that is gone lose as `NoMove`.
- Test against our own UCI binary

**B4 A solid runner that self-play can reuse** (3)
Done when: 1,000 fast games in a row finish without a crash, a hang or engine processes left behind; an engine that crashes or hangs loses its game and the match goes on; an interrupted match continues where it stopped; every game hands its full record (positions, moves, result) to the caller, which is what the self-play of E6 needs.
- Time-outs and clean-up of engine processes
- Continue an interrupted match
- Game record handed to the caller
- 1,000-game test

**B5 Engine version contract** (1)
Done when: the contract is written down (what identifies a version: name, version number, git tag, saved binary; when a new version is made; what never changes once a version is saved), and the first version follows it: its tag (e.g. `ab-0.1`), its binary (e.g. `engines/ab-0.1.exe`), `id name` showing the version, and the saved binary playing through the adapter (B3).
- Contract text in PLAN.md
- Version in the engine's `name`
- Tag and saved binary of the first version
- `bench` in the UCI binary: a deterministic node count, recorded with each version (from CE-15)

**B6 Match history by engine version** (3)
Done when: every match is added to one history, under its two versions and its parameters; nothing is overwritten or counted twice; one command prints all results between two versions, and a rating table of all versions from all games.
- History store (only ever added to)
- Results by version
- Rating table (Elo from all games)

**B7 Opponent ladder, about 300 Elo apart** (3)
Done when: a fixed list of opponents exists, each one a version under the contract (B5) and about 300 Elo from the next: the random engine at the bottom, Stockfish at fixed strengths above it, our own saved versions and engines by others where a step is missing; a match between each pair of neighbours is in the history and confirms the spacing.
- Opponent list with the settings of each
- Neighbour matches
- Ladder table

**B8 Puzzle suite** (1) — *the puzzle part of CE-15; added to the benchmark on 2026-12-15*
Done when: a mate-in-N EPD suite runs from one command and from `cargo test`, and reports solved/total for an engine version; the score is saved with the version's other results.
- EPD loader
- Puzzle run with solved/total
- Puzzle score in the match history (B6)

**B9 The benchmark defined** (3)
Done when: the exact procedure is written down (how many games; which limits: time, depth or nodes; which openings, with both colors; against which opponents; the puzzle suite (B8); what result counts as "better"); one command runs it for a version against the version before it and against the ladder, adds the results to the history and prints the verdict; run twice on the same version, the two results agree within the stated error.
- Benchmark definition in PLAN.md
- One command for the whole benchmark
- First run on the first version, result in CHANGELOG
- Repeat run

---

## E6 – Engine B: self-teaching neural network

*Moved up on 2026-12-15: starts when E9 is done. Self-play runs on the E9 game runner, and every iteration is measured with the E9 benchmark.*

**CE-27 Self-play data generator** (3)
Done when: `selfplay` produces a file of (position features, side to move, game result, search score) from N parallel fast games; throughput recorded.
- Feature encoding (768 + side + castling)
- Game loop on the E9 game runner (B4), with random opening moves for diversity
- Binary output format
- Parallel generation (when E5 is done; one thread until then)

**CE-28 Training script** (3)
Done when: `python train.py data.bin` trains a 768→256→32→1 net, prints loss per epoch, and exports `weights.bin`.
- Data loader
- Model
- Training loop
- Weight export

**CE-29 Rust inference** (3)
Done when: Rust evaluation of 1,000 positions matches PyTorch output within tolerance; inference cost per position recorded.
- Weight file loader
- Forward pass
- Equivalence test against PyTorch dump

**CE-30 Engine B = search + NN eval** (1)
Done when: Engine B is selectable in UCI and the arena; plays legal games.
- Engine B struct wiring NN eval into the shared search
- UCI option to pick engine/weights

**CE-31 Self-play iteration loop** (5)
Done when: at least 3 iterations run end to end (generate → train → play); Elo of each iteration vs fixed Engine A recorded; loss curve saved.
- Iteration script
- Elo matches per iteration (the E9 benchmark)
- Curve plots for the write-up

**CE-32 (stretch) Policy head + MCTS** (5)
Done when: Engine B can search with PUCT using the policy head; compared against alpha-beta + value net.

---

## E10 – SDLC loop for Engine A

The automated system that improves code, from the Nvidia lecture, applied to Engine A: its A\* search and its heuristic. Every change is judged by the benchmark (E9) and recorded in CHANGELOG. It was "future idea 1" in PLAN.md §9; scheduled on 2026-12-15. It is designed only when E9 and E6 are done.

**S1 Design of the SDLC loop** (3)
Done when: a design note says what one cycle of the loop is (where a change comes from, which tests it has to pass, how the benchmark decides to keep or drop it, what is recorded), and the stories of this epic are written from it.
- Design note
- Stories for the loop itself

The Engine A stories below moved here from E4. Each one is a change the loop judges; their order is decided with the design.

**CE-20 A\* mate finder** (5)
Done when: solves a mate-in-2/3/4 set with a reported solve rate and node counts; documented as a goal-directed search with explicit g, h, and goal test.
- Node/state representation and priority queue
- Heuristic (king safety + material)
- Goal test (checkmate)
- Puzzle set test
- Write-up notes

**CE-21 Engine A milestone match** (1)
Done when: 200 games vs Stockfish at UCI_Elo 1500 recorded, result in README.
- Tournament run
- Results table

### Parked: the first breakdown's ideas for Engine A (not scheduled)

Not planned work. Which changes Engine A gets is decided inside the loop; these stay here only so they are not lost.

**CE-16 Move ordering** (3)
Done when: bench nodes at fixed depth drop measurably vs CE-13; each ordering step logged separately.
- MVV-LVA capture ordering
- Killer moves
- History heuristic

**CE-17 Quiescence search** (3)
Done when: puzzle score improves and horizon-effect test positions (a fixed set of 20) are handled correctly.
- Capture-only search at leaves
- Stand-pat
- Delta pruning (optional)

**CE-18 Transposition table** (3)
Done when: bench shows fewer nodes at fixed depth; determinism test still passes; no illegal moves in 500 fast games.
- Zobrist keys wired into position (if not done in CE-7)
- TT entry, replacement scheme
- TT probe/store in search
- Best-move-from-TT ordering

**CE-19 Evaluation upgrade** (3)
Done when: Elo gain vs CE-18 in a 500-game match.
- Piece-square tables
- Mobility
- King safety
- Pawn structure

---

## E5 – Parallelism

**CE-22 Baselines** (1)
Done when: single-thread nodes/second, time-to-depth, and Elo vs Stockfish recorded in CHANGELOG as the reference row.
- Benchmark script
- Record results

**CE-23 Lock-free shared transposition table** (3)
Done when: TT works with N writers without locks (atomic entries, XOR trick or equivalent); determinism test at 1 thread unchanged.
- Atomic entry layout
- Store/probe without locks
- Test under concurrent access

**CE-24 Lazy SMP** (5)
Done when: search runs on 1/2/4/8 threads; no crashes or illegal moves in 500 games; speedup table recorded.
- Thread pool and per-thread search state
- Shared stop flag and time control
- Helper-thread depth offsets
- Speedup and Elo table

**CE-25 Parallel tournament runner** (3)
Done when: the arena plays N games across T threads and prints a results table; wall time scales with T.
- Game runner (the one from E9)
- Thread pool over games
- Results aggregation

**CE-26 Parallelism write-up data** (1)
Done when: final table of nodes/sec, time-to-depth, Elo at 1/2/4/8 threads, with an explanation of sublinear scaling.

---

## E7 – Arena and Elo

*Matches, the match history and the rating table moved to E9 on 2026-12-15. What is left:*

**CE-33 Arena CLI** (3)
Done when: `arena play` (a person against an engine), `arena analyze <fen>` and `arena bestmoves <fen> --n 3` work and are documented. (`arena tournament` and `arena elo` are B10 and B6 in E9.)

**CE-34 Elo pipeline** (3) — *now a cross-check of E9*
Done when: a script runs cutechess-cli matches vs Stockfish at several UCI_Elo settings and Ordo/bayeselo produces a rating table for all engines; the table agrees with the E9 rating table within its error.

**CE-35 (optional) UI** (5)
Decide after E5. Done when: a person can play either engine from a board.

---

## E8 – Write-up and presentation

**CE-36 README and architecture** (3)
Done when: README has architecture diagram, how to build/run, Lichess link, and results tables.

**CE-37 Final report** (5)
Done when: the three topics each have a section with method, measurements, and what did not work.

**CE-38 Presentation/demo** (3)
Done when: live demo script: Lichess game, mate finder on a puzzle, thread speedup, NN Elo curve.
