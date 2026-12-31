# Changes

## 0.8.0 (2026-12-31)

### New

- Known by name: Dark Souls II, Dark Souls, Armored Core VI and Lies of P.
- Known by name: Hades and Hades II.
- Known by name: Hollow Knight, Celeste and Dead Cells.
- Known by name: Undertale and Deltarune.
- Known by name: Microsoft Flight Simulator and Microsoft Flight Simulator 2024.
- Known by name: American Truck Simulator, Farming Simulator 25 and SnowRunner.
- Known by name: NBA 2K25, NBA 2K26, EA Sports FC 24 and eFootball.
- Known by name: Assassin's Creed Origins, Assassin's Creed Odyssey and Assassin's Creed Mirage.
- Known by name: Far Cry 5, Far Cry 6, Watch Dogs 2 and The Division 2.
- Known by name: Call of Duty: Black Ops III, Call of Duty: Black Ops II and Call of Duty: Modern Warfare 3.
- Known by name: Battlefield 3 and Battlefield Hardline.
- Known by name: Resident Evil 3, Resident Evil 7, Alan Wake 2 and Dead Space.
- Known by name: Beat Saber and Blade and Sorcery.
- Known by name: Total War: Warhammer III, Total War: Rome II and Warhammer: Vermintide 2.
- The search knows bg3 as a short name.
- The search knows poe as a short name.
- The search knows hd2 as a short name.
- The search knows sot as a short name.
- The search knows ffxiv and ff14 as a short name.
- The search knows eso as a short name.
- The search knows cp2077 as a short name.
- The search knows l4d2 as a short name.
- “Clip the last ten seconds” as a spoken command.
- “Clip the last forty five seconds” as a spoken command.
- “Clip the last three minutes” as a spoken command.
- J in the player goes ten seconds back.
- Alt+Home goes to the home page.
- Ctrl+D in the library lets go of all ticked clips.

### Fixed

- The installer of ReShade is not taken for a game.
- Special K is not taken for a game.

## 0.7.0 (2026-12-31)

### New

- A minus in front of a word leaves clips with it out of a search, such as `ace -mirage`.
- Short names of shooters work in the search: val, ow2, cod, eft, tf2.
- So do lol, rl, gta5, rdr2, dbd, wow and mc.
- Large numbers of clips have commas, such as 1,204 clips.
- Lengths such as 90 seconds are shown as 1 min 30 s.
- R in the player goes back to normal speed.
- “Screenshot that” as a spoken command.
- “Mark this” as a spoken command.
- “Save the last minute” as a spoken command.
- Racing games known by name: F1 24, F1 25, DiRT Rally 2.0, Assetto Corsa Competizione, Trackmania and iRacing.
- Fighting games known by name: Street Fighter 6, Tekken 8, Mortal Kombat 1 and Guilty Gear Strive.
- Horror games known by name: Resident Evil 2, Resident Evil 4, Resident Evil Village, Outlast 2 and The Outlast Trials.
- Survival games known by name: 7 Days to Die, Project Zomboid, Conan Exiles, Enshrouded, Grounded and Raft.
- Shooters known by name: DOOM Eternal, DOOM: The Dark Ages, Borderlands 3, ULTRAKILL, Titanfall 2, Halo: The Master Chief Collection and Star Wars Battlefront II.
- Games with swords known by name: Chivalry 2, Mordhau, Kingdom Come: Deliverance and Black Myth: Wukong.
- Strategy games known by name: Civilization VI, Age of Empires II, Age of Empires IV, Hearts of Iron IV, Stellaris, Crusader Kings III, RimWorld, Factorio and Cities: Skylines II.
- More games from Blizzard known by name: StarCraft II, Hearthstone, Heroes of the Storm, World of Warcraft Classic and Diablo III.
- Games that came from PlayStation known by name: God of War, God of War Ragnarök, Marvel's Spider-Man, Ghost of Tsushima, The Last of Us Part I, Horizon Zero Dawn and Horizon Forbidden West.
- Open worlds known by name: Skyrim, Fallout 4, Fallout 76, Starfield, Assassin's Creed Valhalla, Assassin's Creed Shadows, S.T.A.L.K.E.R. 2, Monster Hunter Wilds and Monster Hunter: World.
- Online role-playing games known by name: Genshin Impact, Honkai: Star Rail, Zenless Zone Zero, Final Fantasy XIV, Guild Wars 2, Lost Ark, The Elder Scrolls Online and New World.
- Games for friends known by name: Fall Guys, Overcooked! 2, Content Warning, Split Fiction and It Takes Two.

### Faster

- Changes to the library wait for the drive less often.
- Listening for loud moments takes less work.
- The recorder asks only once how many processors there are.

### Fixed

- Clips with “palace” or “place” in their title no longer rank like an ace.
- Videos named like a device of Windows, such as LPT9, can be exported.
- A game with a name that Windows forbids for folders gets a folder all the same.
- Mod managers in the folder of a game are not taken for the game.
- Servers of games in the folder of a game are not taken for the game.

## 0.6.0 (2026-12-31)

### New

- E in the library opens the chosen clips in the editor.
- Ctrl+C in the library copies the chosen clip, ready to paste into a chat.
- Space in the library ticks the chosen clip.
- Page Up and Page Down move three rows in the library.
- Ctrl+C in the player copies the clip.
- Ctrl with the left and right arrows jumps between kills and bookmarks in a clip.
- X in the player takes back what was cut off at the start and the end.
- Ctrl+E in the player opens the export.
- The / key goes to the search field.
- F5 reads the library again.
- A middle click on the tray icon saves a clip.
- The menu of the tray icon can save a long clip too.
- Minecraft is noticed in Lunar Client and Badlion as well.
- Games installed by Amazon Games, itch and Heroic are noticed.
- Searching for “favorite” finds favorites, also together with other words.
- Searching for “recording”, “screenshot” or “imported” finds clips of that kind.
- A [list of all keys](https://github.com/crckndev/haymaker/blob/main/docs/shortcuts.md).

### Faster

- Having thousands of clips ticked no longer slows the library down.
- The library is read without preparing the same questions every time.
- Searching for a game or a map no longer looks into every clip.

## 0.5.0 (2026-12-31)

### New

- Sizes from 1024 GB on are shown in terabytes.
- The keys [, ] and ' can be chosen in the settings.
- “Clip the last fifteen seconds” and “bookmark that” as spoken commands.
- The menu of the tray icon can take a screenshot and mark a moment.
- The menu of the tray icon opens the folder with your clips.
- The keys [ and ] play a clip slower and faster.
- The up and down arrows change the volume in the player.

### Faster

- Searching a large library copies only the clips that it finds.
- Thumbnails are made without copying the picture in between.
- The window looks through its pictures only after one was added, not with every frame.

## 0.4.0 (2026-12-30)

### New

- More games are known by name: Stardew Valley, Balatro, Cuphead,
  Hollow Knight: Silksong, Sons of the Forest, The Forest,
  Warhammer 40,000: Darktide, Deep Rock Galactic and Euro Truck Simulator 2.
- “Clip the last thirty seconds” as a spoken command.
- Home and End jump to the start and the end of a clip.
- Shift with the left and right arrows moves one second in a clip.
- Home and End go to the first and the last clip in the library.
- The forward button of a mouse goes forward again after going back.
- Ctrl with 1 to 6 opens the pages of the window, and Ctrl with a comma opens the settings.

## 0.3.0 (2026-12-30)

### New

- Clips from a controller. Settings, Keys and voice has a new part where every action can get its
  own buttons, such as View and RB together. Holding them saves a long clip, like the clip key.
  This is for Xbox controllers and others that act like one, and nothing is set at first.
- The middle and side buttons of a mouse can be chosen as keys by pressing them.

## 0.2.0 (2026-12-30)

### New

- An installer, `Haymaker-Setup.exe`. It needs no administrator rights, updates an older version,
  and can be removed in Windows' settings. Clips and settings always stay.
- Haymaker can tell you when there is a new version. It asks once whether you want that, looks at
  the latest release on GitHub, sends nothing about your PC, and never does it while a game runs.
  Settings, About has a button to check right away.

### Changed

- The two programs are no longer separate downloads, because they only work together. They are in
  the installer and in the zip file.

## 0.1.0 (2026-12-29)

The first release. It has been tried on one PC, with an NVIDIA graphics card and Windows 11.

### Recording

- Keeps the last minutes of a game. A tap on F9 saves 30 seconds, holding it saves two minutes.
- Records the desktop too: click "Waiting for a game" at the top left and choose a screen. A game
  takes over when it starts, and the desktop comes back afterwards. This records everything on
  that screen, so it is off until you turn it on.
- Game, voice chat and microphone are separate tracks.
- Clips by voice: say the name and "clip that". Nothing you say leaves the PC.
- Video is encoded by the graphics card: directly on NVIDIA, through Media Foundation on others.

### Automatic clips

- Counter-Strike 2, through Valve's Game State Integration.
- Rainbow Six Siege and Fortnite, from the replays that they write.
- Loud moments in every other game.

### Window

- Home page, library grouped by match, albums, player, statistics and settings.
- Pages, cards, menus, dialogs, tabs and buttons are animated.
- The window remembers its screen and its place, and stays open when a game starts. Settings can
  make it close instead.
- A panel over the game with the latest clips, on Alt+F9.

### Editor

- Several tracks, speed ramps, titles, captions, filters, effects, transitions and music.
- Vertical video, and montages that cut to the beat of a song.
- Clips that were only cut are copied without loss.

### Good to know

- The programs are not signed yet, so Windows may show a warning at the first start.
- AMD, Intel, Windows 10 and HDR are written, but were never run on the real thing.
- Automatic clips were tested with made-up matches and sample replays, not yet with whole real
  matches.
- Recording the desktop was tested with a test picture, not yet in daily use.
