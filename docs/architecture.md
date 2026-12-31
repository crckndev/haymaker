# How it is put together

There are two programs. A problem in one of them does not affect the other, and nothing but the
small one runs while you play.

```
engine.exe  always on, no window          haymaker.exe  only while it is open
  finds games                               library, player, editor, settings
  picture: capture > NV12 > encoder         --panel: the panel over a game
  sound: game, voice chat, microphone
  the last minutes, in short files     <--- named pipe --->
  keys, notes, tray icon
  automatic clips

engine.exe --pack    makes the file of one clip, and ends
engine.exe --read    reads one replay of a game, and ends
engine.exe --listen  knows the words of voice commands, only while they are on
```

`crates/pad` asks Windows for the buttons of a controller, and only does so while one is set.
`crates/setup` is the installer, which carries both programs in itself.

## From the game to a file

1. **Capture.** Windows copies the game's window into a texture, once per recorded picture and not
   once per picture of the game. Where Windows would draw a frame around the window, the game's
   part of the screen is captured instead, and only while the game is in front.
2. **Conversion.** A shader turns the picture into NV12 and scales it if needed. Two pictures are
   converted at once, because every interruption of the game costs more than the conversion
   itself.
3. **Encoding.** NVIDIA's encoder is used directly, and others through Media Foundation. Without a
   video chip, the processor does it at a lower quality.
4. **The last minutes.** Pictures and uncompressed sound go into files of about eight seconds that
   start with a picture that stands alone. The oldest are deleted. They are written past
   Windows' file cache, so that the game's files stay in it.
5. **A clip.** Pressing the key only marks a part of these files. Once the game is not in front,
   another process copies the pictures into an MP4 file as they are and compresses the sound.

Sound is placed by the time that Windows gives each packet, because sound cards and the screen run
on different clocks.

## Automatic clips

`crates/detect` turns what a game reports into moments, and `rules.rs` turns moments into clips.

- **Counter-Strike 2** sends its state to a port on the same PC while it runs. The file that
  switches this on is only written when the user asks for it.
- **Rainbow Six Siege** writes a replay per round. Times in it follow the timer at the top of the
  screen. When a clip is made, that timer is read from the recorded pictures with Windows' own
  text recognition, which gives the exact place.
- **Fortnite** writes a replay per match, with the time at which it began.
- **Other games** only have sound: something is going on when it is much louder than usual.

Reading replays depends on formats that nobody has documented. If an update of a game changes them,
there are no automatic clips from it, and everything else keeps working.

## Where things are kept

| What | Where |
|---|---|
| Settings | `%LOCALAPPDATA%\Haymaker\settings.json` |
| Clips | The folder from the settings, one folder per game |
| List of clips | `library.db` in the same folder. It can be put together again from the files next to the videos |
| The last minutes | `buffer` in the same folder, or another drive from the settings |
