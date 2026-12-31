# Contributing

Reports from other hardware help the most. So far, everything was only tried on one PC with an
NVIDIA graphics card and Windows 11.

## Reporting a problem

Please use the form under Issues. It asks for your Windows version and your graphics card, because
most problems with recording depend on them. Do not attach videos with other people's names or
voices in them.

## Changing something

1. For anything larger than a fix, open an issue first, so that we can talk about it.
2. `cargo fmt --all`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` have to
   pass. Tests that need footage or replay files are left out by default, and say what they need.
3. `cargo xtask audit` looks for personal details. Please run it before you publish a branch.

Things that a change must keep:

- **Nothing touches a game.** No injection, no hooks, no reading of a game's memory. Programs are
  opened with the weakest rights that work.
- **The recorder stays small.** It has no database, no asynchronous runtime and no interface
  library. Whatever takes memory or time runs in a process of its own, after the game or at the
  lowest priority.
- **Nothing leaves the PC.** No accounts, no statistics, no keys in the program.

If something makes the recorder faster or slower, `cargo run --release -p bench -- ab` tells by how
much. Please add its result.

By contributing, you agree that your work is published under the GPL-3.0.

## Adding a game

Games are in the list `KNOWN` in `crates/engine/src/games.rs`: the name of the program in small
letters, and the name to show. Games from the usual stores are found without it, by their folder.

## Adding a short name for the search

They are in `nicknames` in `crates/library/src/model.rs`, in small letters with spaces between them.

## Adding a spoken command

They are in `PHRASES` in `crates/voice/src/lib.rs`, in small letters without signs. Please add them to
the text in `crates/app/src/settings_page.rs` too, because that is where people read them.
