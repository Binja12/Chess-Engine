# engine-ab: versions and design notes

Engine A, the alpha-beta engine. This file keeps what each version does and why it was built that
way. `CHANGELOG.md` (from `PLAN.md`) is the short one-line-per-change log with bench and match
results; this file holds the longer notes behind it.

## Versions

### v0.1: plain minimax (in progress, branch `CE-12-engine-ab-alpha-beta`)

What it does:

- **Evaluation:** material only, in centipawns: pawn 100, knight 300, bishop 300, rook 500,
  queen 900 (the king counts 0, it is never captured). From the side to move's point of view, like
  `get_eval` in the `Engine` trait.
- **Search:** minimax in its one-function form. Every score is from the side to move's point of
  view: a child's score is from the opponent's view, so it is negated, and every node takes the
  maximum. No pruning yet.
- **End of the game inside the search:** a position with no legal moves is checkmate or stalemate
  (0). This is checked before the depth, so a mate at the bottom of the tree still counts as a
  mate.
- **Mate scores carry the distance:** a checkmated position scores `-(MATE - ply)`, `MATE` being
  1,000,000 and `ply` its distance in half-moves from the root (passed down, root children are
  ply 1). So the normal `score > best` comparison prefers a faster mate, and the losing side the
  slowest one.
- **Root (`search_root`):** every root move is searched separately, then sorted best first and cut
  to the `n` best. Each comes with its line (design choice 1).
- **Depth:** in half-moves (plies), as in UCI and `SearchLimits`. Taken from the limits, or
  `DEFAULT_DEPTH` (3) when they give none; at most `MAX_DEPTH` (64); depth 0 is searched as
  depth 1 so there is always a move. Time and node limits are not used yet.
- **Two ways to ask (design choice 2):** `get_moves` is the fast way: the search keeps no lines
  and reports nothing. `get_moves_with_info` keeps the lines and reports once, when the search is
  done: the depth, the best move's score, the positions searched and the best line. Both give the
  same moves in the same order.
- **Reported score:** a mate score becomes a number of moves (`Score::Mate`: positive when the
  side to move mates, negative when it gets mated), anything else is in centipawns.
- **Nodes:** every position the search reaches below the root counts as one node. At depth 1 that
  is the number of legal moves.

Not done yet: alpha-beta pruning, move ordering, time and node limits, and stopping: the engine
hands out its run flag (`run_flag`), but the search does not read it yet.

Tests: all 35 `engine-ab` tests pass (19 from before, 16 in `tests/info_tests.rs` for the two
ways to ask and the reports).

## Design choices

### 1. Lines are kept on the stack, in a fixed-size array (`Line`)

**What was needed.** Besides its score, each node keeps its best line: its best move followed by
the best line of that move's child. The root's lines are what UCI will report later (`info pv`)
and what shows what the engine "thinks".

**Why every node needs its own line.** The search goes depth first, so every node on the current
path is open at the same time, and each one holds its own best so far while the nodes below it
are still working. Example, depth 2:

```
          Root (White)
         /           \
        A             B
      /   \         /   \
    a1     a2     b1     b2
    +3     -1     -5     -4
```

While B's node holds its best so far (b1), the root still has to hold its own (A a2), because B
may turn out worse. Two lines alive at once need two places. This is the same as the score: every
call of `minmax` already has its own local `best`, one per level, kept on the call stack. Lines
are kept the same way.

**Why not a `Vec`.** A `Vec` keeps its moves on the heap: creating one asks the memory allocator
for space, which is slow next to the rest of the work at a node, and there are millions of nodes.
A local variable on the stack costs nothing to create: a call reserves its whole stack frame in
one step.

**What was built.**

- `Line` (in `src/line.rs`): a fixed array of `MAX_DEPTH` (64) moves plus a length, like
  `MoveList` in the board crate. A move is 2 bytes, so a line is 128 bytes, inside the stack frame.
  At depth 64 all open lines together are about 8 KB.
- `minmax(pos, depth, line: &mut Line) -> i32`: the parent passes a `Line` for the child to fill
  (option B), so a line is not copied on every return.
- In each call: `line.clear()` at the start; when a child's score beats `best`,
  `line.set(mv, &child_line)` makes the line "this move, then the child's line". One local
  `child_line` is reused for all children.
- At the root, each root move's line becomes a `Vec`: one per root move, not one per node, so it
  costs nothing that matters.

**Other options that were considered.**

| Option | Result |
|---|---|
| One shared path `Vec` (push going down, pop coming up) and one shared best line | Wrong: the child's continuation is already popped when a node chooses, and deeper nodes overwrite a higher node's best line. |
| A pair of `Vec`s per root move, shared by its whole subtree | Works to depth 2 only: from depth 3 two open nodes inside one subtree overwrite each other. |
| A new `Vec` in every call | Correct but slow: a heap allocation in every call. |
| The child returns its `Vec` and the parent pushes its move at the end (line stored reversed) | Correct, no copying, but still allocates once in most nodes just above the leaves. |
| One table of `depth × depth` moves, created once before the search | Correct and as fast as `Line`; same memory. More bookkeeping, since the call stack already does this for us. |

Real engines do much the same: Stockfish (from memory) keeps the line of each node that needs one
in a fixed-size local array on the stack and copies "move + child's line" into it.

### 2. Two ways to ask: one search, compiled twice (`LineKeeper`)

**What was needed.** Two kinds of caller. A match or a benchmark only wants the best move, as
fast as possible. A GUI also wants the line the engine expects. Keeping lines is extra work at
every node (a new `Line` of 128 bytes, and a copy each time the best move changes), so the caller
that does not need them should not pay for them.

**What was built.**

- `LineKeeper` (in `src/line.rs`): a trait for "what the search does with a node's best line":
  `new`, `clear`, `set`, `as_slice`.
- Two keepers: `Line` keeps the line (design choice 1). `NoLine` has no fields and every method
  is empty.
- `minmax` and `search_root` are written once, for any keeper (`fn minmax<L: LineKeeper>`). Rust
  compiles a generic function once per type it is used with, so there are two compiled searches:
  one with the line work, and one where the empty methods are gone and nothing is left of it.
- `get_moves` runs the search with `NoLine`, `get_moves_with_info` with `Line`. The scores, and
  so the moves and their order, are the same: the keeper never takes part in a comparison.

**Other options that were considered.**

| Option | Result |
|---|---|
| One search with `Option<&mut Line>` (or a `bool` parameter) | One copy of the code, but a check at every node at run time. |
| Two search functions, one with lines and one without | No check, but every change to the search is written twice and must stay identical. |
| A compile-time flag (`const LINES: bool`) with `if LINES` around the line work | Compiled twice like the trait, and simple to read. It removes the code inside the `if`s, but the `Line` values stay in the signature, and line work that is not wrapped still runs. |
| A trait with two keepers (chosen) | Compiled twice; the fast search has no line to create, pass or copy, and nothing can be forgotten. |

**Measured (2026-12-15, release build, best of 5, two runs).** Lines against no lines, same
moves:

| Position | Nodes | No lines | Lines | Lines / no lines |
|---|---|---|---|---|
| Start, depth 5 | 5,072,212 | 4382 ms, 3313 ms | 4309 ms, 3532 ms | 0.98, 1.07 |
| Kiwipete, depth 4 | 4,185,552 | 5423 ms, 5324 ms | 5367 ms, 5259 ms | 0.99, 0.99 |

No difference that can be told from noise: the two runs of the same search differ more from each
other than lines differ from no lines. In plain minimax the time goes to generating and playing
moves (about 1 microsecond per node), and the line work is small next to it. The measurement is
worth repeating when the search gets faster per node.
