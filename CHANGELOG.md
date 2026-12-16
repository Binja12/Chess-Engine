# Changelog

One line per change to an engine (`PLAN.md`): the date, what changed, the bench signature, and the
measured result (Elo, perft, puzzles, games). The record of "did I already try this, and what did
it give". The longer reasons behind each version are in each engine's `VERSIONS.md`.

`bench` does not exist yet (CE-15), and matches between versions need the UCI binary (CE-10); until
then the result column holds what can be measured.

| Date | Change | Bench | Result |
|---|---|---|---|
| 2026-12-02 | CE-12 `engine-ab` v0.1: material eval (P 100, N/B 300, R 500, Q 900) + minimax with lines, mate scores by distance | n/a | 19/19 tests; at depth 2 vs the random engine, 10 games: +2 =8 -0 |
| 2026-12-15 | CE-12 `engine-ab`: the CE-10 `Engine` trait (name `AB`, run flag handle, `get_moves_with_info` with one report: depth, score, nodes, line); `get_moves` searches without lines (`LineKeeper`: one search compiled for `Line` and for `NoLine`); the search counts nodes | n/a | 35/35 tests; lines against no lines, release: start depth 5 (5,072,212 nodes) 0.98 and 1.07, Kiwipete depth 4 (4,185,552 nodes) 0.99 and 0.99: no difference beyond noise |
| 2026-12-15 | CE-13 `engine-ab`: alpha-beta (`alphabeta`) replaces minimax in the search; the root keeps the `n` best moves and uses the worst kept one as its bound; `minmax` stays as the fixed reference of the equivalence tests | n/a | 40/40 tests; same 5 best moves as minimax at depth 3 on 50 positions, nodes 1,321,258 (minimax) against 268,608; release, 4 positions, best move: depth 4 14.0 s against 0.12 s, depth 5 491 s against 2.6 s |
| 2026-12-16 | CE-14 `engine-ab`: the search goes depth by depth (1, 2, 3, ...) and answers from the last finished depth; it stops on a depth, time or node limit or when the run flag is lowered (`SearchControl`), and raises the flag itself when it starts; one report per finished depth; `uci ab` runs it; `lib.rs` split into `search`, `control`, `eval`, `minimax` | n/a (no `bench` yet) | 62/62 `engine-ab` tests, 156/156 `uci` tests; same 5 best moves as minimax at depth 3 on 50 positions, nodes of depths 1 to 3 together 1,362,218 (minimax) against 291,185; release, start position: `go movetime 1000` reaches depth 6, `go nodes 5000` ends after depth 4 at 2,186 nodes. Not covered: a stop that arrives before the search starts can be lost |
| 2026-12-16 | CE-14 `engine-ab`: only the caller writes the run flag (`false` to stop, `true` again before the next search); the search only reads it, and a new engine's flag starts `true`. Before, the search raised the flag when it started and could erase a stop that arrived just before | n/a (no `bench` yet) | 545/545 tests in the workspace; `go depth 60` with `stop` right behind it answers every time (20 rounds on 6 positions), and so does a clock that leaves no time for the move (10 rounds on 6 positions); `uci_ab_tests` 15/15 four runs in a row |
