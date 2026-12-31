# Haymaker

A game clip recorder for Windows that stays out of the game's way. Written in Rust.

It keeps the last minutes of your game. Press a key, and they become a clip. In some games it
makes clips by itself: kills, aces, wins.

![The home page, with the latest match and the newest clips](docs/pictures/home.webp)

## Download

Get `Haymaker-Setup.exe` from the
[latest release](https://github.com/crckndev/haymaker/releases/latest) and start it. It needs no
administrator rights. The programs are not signed yet, so Windows may show a warning.

There is also a zip file that needs no installing. Unpack it anywhere and start `haymaker.exe`,
but keep `engine.exe` next to it, that is the recorder.

It has been tried on one PC with an NVIDIA graphics card and Windows 11. Everything for other
hardware is written, but not proven. What changed is in [CHANGELOG.md](CHANGELOG.md).

## What it does

- **Saves what just happened.** A tap on F9 saves the last 30 seconds, holding it saves two
  minutes. All keys and lengths can be changed.
- **Records the desktop too.** Click "Waiting for a game" and choose a screen. A game takes over
  when it starts. Off until you turn it on.
- **Listens, if you want.** Say the name and "clip that". It uses the speech recognition of
  Windows, and nothing you say leaves the PC.
- **Works with a controller.** Any buttons pressed together can save a clip.
- **Clips by itself.** Counter-Strike 2 reports kills through Valve's Game State Integration.
  Rainbow Six Siege and Fortnite are read from the replays that they write. In every other game,
  loud moments can be found by their sound.
- **Keeps sounds apart.** Game, voice chat and microphone each get a track, so any of them can be
  muted in a clip later.
- **Library.** Clips are grouped by match, with map, score and a mark for every kill.
- **Editor.** Several tracks, speed ramps, titles, captions, filters, effects, transitions, music,
  vertical video, and montages that cut to the beat of a song.
- **Copies without loss.** Clips that were only cut are not encoded again.
- **Panel over the game.** Alt+F9 shows the latest clips without leaving the game.
- **Keys for everything.** They are listed in [docs/shortcuts.md](docs/shortcuts.md).

![The editor, with a title over a montage of eleven clips](docs/pictures/editor.webp)

| A clip | The library |
|---|---|
| ![A clip in the player, with a mark for every kill](docs/pictures/player.webp) | ![Clips grouped by match](docs/pictures/library.webp) |

The clips in these pictures are drawn for them. They are not from a real match.

## How it stays light

- It takes only the pictures that it keeps, converts them on the graphics card and hands them to
  its video chip. They never pass through normal memory uncompressed.
- The last minutes are kept in short files on a drive, or in memory if you prefer that.
- Cutting, mixing and searching wait until the game is not in front.
- The recorder is a small program of its own. The window with your clips is another one that does
  not have to run while you play.

## What it does not do

- It puts nothing into a game and never reads a game's memory.
- It has no account and collects nothing. The only thing it ever uses the network for is to ask
  GitHub for the latest version, and only if you turn that on.

## Help

- [All keys](docs/shortcuts.md)
- [Automatic clips](docs/automatic-clips.md)
- [Clips by voice](docs/voice.md)
- [Clips from a controller](docs/controllers.md)
- [How much space it takes](docs/storage.md)
- [What it knows about you](docs/privacy.md)
- [If something does not work](docs/troubleshooting.md)
- [Installing, updating and removing](docs/installing.md)
- [Searching for clips](docs/search.md)

## Building

You need Windows 10 (2004) or newer, the Visual Studio C++ build tools and Rust. The right Rust
version is picked up from `rust-toolchain.toml`.

    cargo build --release
    target\release\haymaker.exe

`cargo xtask package` makes a zip file with everything in it, and the installer. Before that, it checks the programs
for personal details and secrets. `cargo xtask audit` does the same for the repository.

## How it is built

| Folder | What is in it |
|---|---|
| `crates/engine` | The recorder: keys, notes, tray icon, the last minutes, finishing clips |
| `crates/app` | The window: library, player, editor, settings, and the panel over the game |
| `crates/capture`, `crates/gpu`, `crates/encode` | From the game's picture to compressed video |
| `crates/sound` | Recording single programs and microphones, and playing sound |
| `crates/detect` | Finding out what happens in a match |
| `crates/voice` | Commands by voice |
| `crates/pad` | Buttons of a controller |
| `crates/edit` | Everything that the editor does, without its window |
| `crates/library` | The list of clips |
| `crates/setup` | The installer |
| `tools/bench` | A stand-in game, and a test of what the recorder costs |

## Measuring

`tools/bench` runs a stand-in game that keeps the graphics card busy, switches the recorder on and
off in random order, and reports the difference in frame rate with its 95% range.

    cargo run --release -p bench -- ab

## What is next

See [ROADMAP.md](ROADMAP.md).

## License

GPL-3.0. See [LICENSE](LICENSE), and [NOTICES.md](NOTICES.md) for the work of others that is in
here.
