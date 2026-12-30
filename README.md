# Chess-Engine

## Playing a match

```powershell
cargo build --release -p uci -p arena
```

```powershell
target/release/arena.exe heu ab random
```

The arguments are a match type and two engines, all named in `arena.toml` (`--config FILE` in front
reads another file). The match and its games are saved in `results/games.db`, and the totals are
printed. The exit code is 0 when the match was played, 1 when something went wrong and 2 for a
wrong command line.

Building the arena needs a C compiler for SQLite. With Rust's GNU toolchain on Windows:

```powershell
winget install --id BrechtSanders.WinLibs.POSIX.MSVCRT -e
```

## Stockfish (the reference engine)

The arena plays our engines against Stockfish. Stockfish is not in git: download it once.

- **Path:** `engines/stockfish/stockfish-windows-x86-64-universal.exe`
- **Version:** Stockfish 19 (`id name Stockfish 19`)
- **From:** <https://github.com/official-stockfish/Stockfish/releases/download/sf_19/stockfish-windows-x86-64-universal.zip>
  (SHA-256 `3c8bf1f9ea66a09350a40df4f632288285ac206d99f33ab5842c408fc30b48a7`)

Only the exe and its license (`Copying.txt`) are unpacked from the zip, into `engines/stockfish/`.
