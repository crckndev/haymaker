# Recorder

A game clip recorder for Windows that stays out of the game's way. Written in Rust.

It is not finished. There is nothing to install yet.

## How it works

- The recorder copies only the frames it keeps, converts them on the GPU, and hands them to the
  video encoder chip. Frames never pass through system memory uncompressed.
- It never injects anything into a game and never reads a game's memory.
- The recorder is its own small program. The window you look at your clips in is a separate one
  that does not have to run while you play.

## Building

You need Windows 10 (2004) or newer, the Visual Studio C++ build tools and Rust. The right Rust
version is picked up from `rust-toolchain.toml`.

    cargo build --release

`cargo xtask audit` checks the repository, or any files you name, for personal details and
secrets.

## Trying the interface

The recorder does not feed the interface yet. `tools/samples` makes a library of drawn clips to
look at. It needs an NVIDIA card and `ffmpeg`.

    cargo run --release -p samples -- library FOLDER
    cargo run --release -p app -- FOLDER

## Measuring

`tools/bench` runs a stand-in game that keeps the GPU busy, switches the recorder on and off in
random order, and reports the difference in frame rate with its 95% range.

    cargo run --release -p bench -- ab

## License

GPL-3.0. See [LICENSE](LICENSE).
