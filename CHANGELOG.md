# Changelog

One line per change to an engine (`PLAN.md`): the date, what changed, the bench signature, and the
measured result (Elo, perft, puzzles, games). The record of "did I already try this, and what did
it give". The longer reasons behind each version are in each engine's `VERSIONS.md`.

`bench` does not exist yet (CE-15), and matches between versions need the UCI binary (CE-10); until
then the result column holds what can be measured.

| Date | Change | Bench | Result |
|---|---|---|---|
| 2026-12-02 | CE-12 `engine-ab` v0.1: material eval (P 100, N/B 300, R 500, Q 900) + minimax with lines, mate scores by distance | n/a | 19/19 tests; at depth 2 vs the random engine, 10 games: +2 =8 -0 |
