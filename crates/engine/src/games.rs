//! Tells games from everything else, by the name and the place of their program. Programs are
//! opened with the weakest right there is, and nothing is read from their memory.

use settings::{GameRule, Settings};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub window: isize,
    pub process: u32,
    /// File name of the program.
    pub program: String,
    /// "cs2", "siege" and "fortnite" for the games with clips of their own, or the full name.
    pub key: String,
    pub name: String,
}

const KNOWN: &[(&str, &str)] = &[
    ("cs2.exe", "Counter-Strike 2"),
    ("rainbowsix.exe", "Rainbow Six Siege"),
    ("rainbowsix_vulkan.exe", "Rainbow Six Siege"),
    ("rainbowsix_dx11.exe", "Rainbow Six Siege"),
    ("fortniteclient-win64-shipping.exe", "Fortnite"),
    ("valorant-win64-shipping.exe", "Valorant"),
    ("r5apex.exe", "Apex Legends"),
    ("r5apex_dx12.exe", "Apex Legends"),
    ("overwatch.exe", "Overwatch 2"),
    ("rocketleague.exe", "Rocket League"),
    ("league of legends.exe", "League of Legends"),
    ("dota2.exe", "Dota 2"),
    ("deadlock.exe", "Deadlock"),
    ("project8.exe", "Deadlock"),
    ("csgo.exe", "Counter-Strike: Global Offensive"),
    ("gta5.exe", "Grand Theft Auto V"),
    ("gta5_enhanced.exe", "Grand Theft Auto V"),
    ("rdr2.exe", "Red Dead Redemption 2"),
    ("rustclient.exe", "Rust"),
    ("escapefromtarkov.exe", "Escape from Tarkov"),
    ("tslgame.exe", "PUBG: Battlegrounds"),
    ("cod.exe", "Call of Duty"),
    ("modernwarfare.exe", "Call of Duty: Modern Warfare"),
    ("blackopscoldwar.exe", "Call of Duty: Black Ops Cold War"),
    ("bf6.exe", "Battlefield 6"),
    ("bf2042.exe", "Battlefield 2042"),
    ("bfv.exe", "Battlefield V"),
    ("bf1.exe", "Battlefield 1"),
    ("bf4.exe", "Battlefield 4"),
    ("minecraft.windows.exe", "Minecraft"),
    ("robloxplayerbeta.exe", "Roblox"),
    ("destiny2.exe", "Destiny 2"),
    ("warframe.x64.exe", "Warframe"),
    ("deadbydaylight-win64-shipping.exe", "Dead by Daylight"),
    ("phasmophobia.exe", "Phasmophobia"),
    ("among us.exe", "Among Us"),
    ("discovery.exe", "The Finals"),
    ("marvel-win64-shipping.exe", "Marvel Rivals"),
    ("eldenring.exe", "Elden Ring"),
    ("nightreign.exe", "Elden Ring Nightreign"),
    ("cyberpunk2077.exe", "Cyberpunk 2077"),
    ("witcher3.exe", "The Witcher 3"),
    ("sotgame.exe", "Sea of Thieves"),
    ("forzahorizon5.exe", "Forza Horizon 5"),
    ("forzahorizon4.exe", "Forza Horizon 4"),
    ("fc25.exe", "EA Sports FC 25"),
    ("fc26.exe", "EA Sports FC 26"),
    ("huntgame.exe", "Hunt: Showdown"),
    ("squadgame.exe", "Squad"),
    ("palworld-win64-shipping.exe", "Palworld"),
    ("helldivers2.exe", "Helldivers 2"),
    ("tf_win64.exe", "Team Fortress 2"),
    ("gmod.exe", "Garry's Mod"),
    ("dayz_x64.exe", "DayZ"),
    ("arma3_x64.exe", "Arma 3"),
    ("armareforgersteam.exe", "Arma Reforger"),
    ("terraria.exe", "Terraria"),
    ("brawlhalla.exe", "Brawlhalla"),
    ("osu!.exe", "osu!"),
    ("geometrydash.exe", "Geometry Dash"),
    ("lethal company.exe", "Lethal Company"),
    ("repo.exe", "R.E.P.O."),
    ("peak.exe", "PEAK"),
    ("haloinfinite.exe", "Halo Infinite"),
    ("left4dead2.exe", "Left 4 Dead 2"),
    ("portal2.exe", "Portal 2"),
    ("payday3-win64-shipping.exe", "Payday 3"),
    ("payday2_win32_release.exe", "Payday 2"),
    ("wow.exe", "World of Warcraft"),
    ("diablo iv.exe", "Diablo IV"),
    ("pathofexile2steam.exe", "Path of Exile 2"),
    ("pathofexilesteam.exe", "Path of Exile"),
    ("enlisted.exe", "Enlisted"),
    ("aces.exe", "War Thunder"),
    ("worldoftanks.exe", "World of Tanks"),
    ("hitman3.exe", "Hitman"),
    ("sekiro.exe", "Sekiro"),
    ("darksoulsiii.exe", "Dark Souls III"),
    ("bg3.exe", "Baldur's Gate 3"),
    ("bg3_dx11.exe", "Baldur's Gate 3"),
    ("hogwartslegacy.exe", "Hogwarts Legacy"),
    ("satisfactory-win64-shipping.exe", "Satisfactory"),
    ("subnautica.exe", "Subnautica"),
    ("valheim.exe", "Valheim"),
    ("stardew valley.exe", "Stardew Valley"),
    ("balatro.exe", "Balatro"),
    ("cuphead.exe", "Cuphead"),
    ("hollow knight silksong.exe", "Hollow Knight: Silksong"),
    ("sonsoftheforest.exe", "Sons of the Forest"),
    ("theforest.exe", "The Forest"),
    ("darktide.exe", "Warhammer 40,000: Darktide"),
    ("fsd-win64-shipping.exe", "Deep Rock Galactic"),
    ("eurotrucks2.exe", "Euro Truck Simulator 2"),
    ("vrchat.exe", "VRChat"),
    ("bodycam-win64-shipping.exe", "Bodycam"),
    ("readyornot-win64-shipping.exe", "Ready or Not"),
    (
        "insurgencyclient-win64-shipping.exe",
        "Insurgency: Sandstorm",
    ),
    ("hll-win64-shipping.exe", "Hell Let Loose"),
    ("arkascended.exe", "ARK: Survival Ascended"),
    ("shootergame.exe", "ARK: Survival Evolved"),
    ("beamng.drive.x64.exe", "BeamNG.drive"),
    ("assettocorsa.exe", "Assetto Corsa"),
    ("acs.exe", "Assetto Corsa"),
    ("f1_24.exe", "F1 24"),
    ("f1_25.exe", "F1 25"),
    ("dirtrally2.exe", "DiRT Rally 2.0"),
    ("ac2-win64-shipping.exe", "Assetto Corsa Competizione"),
    ("trackmania.exe", "Trackmania"),
    ("iracingsim64dx11.exe", "iRacing"),
    ("streetfighter6.exe", "Street Fighter 6"),
    ("polaris-win64-shipping.exe", "Tekken 8"),
    ("mk12.exe", "Mortal Kombat 1"),
    ("ggst-win64-shipping.exe", "Guilty Gear Strive"),
    ("re2.exe", "Resident Evil 2"),
    ("re4.exe", "Resident Evil 4"),
    ("re8.exe", "Resident Evil Village"),
    ("outlast2.exe", "Outlast 2"),
    ("totclient-win64-shipping.exe", "The Outlast Trials"),
    ("7daystodie.exe", "7 Days to Die"),
    ("projectzomboid64.exe", "Project Zomboid"),
    ("conansandbox.exe", "Conan Exiles"),
    ("enshrouded.exe", "Enshrouded"),
    ("maine-win64-shipping.exe", "Grounded"),
    ("raft.exe", "Raft"),
    ("doometernalx64vk.exe", "DOOM Eternal"),
    ("doomthedarkages.exe", "DOOM: The Dark Ages"),
    ("borderlands3.exe", "Borderlands 3"),
    ("ultrakill.exe", "ULTRAKILL"),
    ("titanfall2.exe", "Titanfall 2"),
    (
        "mcc-win64-shipping.exe",
        "Halo: The Master Chief Collection",
    ),
    ("starwarsbattlefrontii.exe", "Star Wars Battlefront II"),
    ("chivalry2-win64-shipping.exe", "Chivalry 2"),
    ("mordhau-win64-shipping.exe", "Mordhau"),
    ("kingdomcome.exe", "Kingdom Come: Deliverance"),
    ("b1-win64-shipping.exe", "Black Myth: Wukong"),
    ("civilizationvi.exe", "Civilization VI"),
    ("civilizationvi_dx12.exe", "Civilization VI"),
    ("aoe2de_s.exe", "Age of Empires II"),
    ("reliccardinal.exe", "Age of Empires IV"),
    ("hoi4.exe", "Hearts of Iron IV"),
    ("stellaris.exe", "Stellaris"),
    ("ck3.exe", "Crusader Kings III"),
    ("rimworldwin64.exe", "RimWorld"),
    ("factorio.exe", "Factorio"),
    ("cities2.exe", "Cities: Skylines II"),
    ("sc2_x64.exe", "StarCraft II"),
    ("hearthstone.exe", "Hearthstone"),
    ("heroesofthestorm_x64.exe", "Heroes of the Storm"),
    ("wowclassic.exe", "World of Warcraft Classic"),
    ("diablo iii64.exe", "Diablo III"),
    ("gow.exe", "God of War"),
    ("gowr.exe", "God of War Ragnarök"),
    ("spider-man.exe", "Marvel's Spider-Man"),
    ("ghostoftsushima.exe", "Ghost of Tsushima"),
    ("tlou-i.exe", "The Last of Us Part I"),
    ("horizonzerodawn.exe", "Horizon Zero Dawn"),
    ("horizonforbiddenwest.exe", "Horizon Forbidden West"),
    ("skyrimse.exe", "Skyrim"),
    ("fallout4.exe", "Fallout 4"),
    ("fallout76.exe", "Fallout 76"),
    ("starfield.exe", "Starfield"),
    ("acvalhalla.exe", "Assassin's Creed Valhalla"),
    ("acshadows.exe", "Assassin's Creed Shadows"),
    ("stalker2-win64-shipping.exe", "S.T.A.L.K.E.R. 2"),
    ("monsterhunterwilds.exe", "Monster Hunter Wilds"),
    ("monsterhunterworld.exe", "Monster Hunter: World"),
    ("genshinimpact.exe", "Genshin Impact"),
    ("starrail.exe", "Honkai: Star Rail"),
    ("zenlesszonezero.exe", "Zenless Zone Zero"),
    ("ffxiv_dx11.exe", "Final Fantasy XIV"),
    ("gw2-64.exe", "Guild Wars 2"),
    ("lostark.exe", "Lost Ark"),
    ("eso64.exe", "The Elder Scrolls Online"),
    ("newworld.exe", "New World"),
    ("fallguys_client_game.exe", "Fall Guys"),
    ("overcooked2.exe", "Overcooked! 2"),
    ("content warning.exe", "Content Warning"),
    ("splitfiction.exe", "Split Fiction"),
    ("ittakestwo.exe", "It Takes Two"),
    ("darksoulsii.exe", "Dark Souls II"),
    ("darksoulsremastered.exe", "Dark Souls"),
    ("armoredcore6.exe", "Armored Core VI"),
    ("lop-win64-shipping.exe", "Lies of P"),
    ("hades.exe", "Hades"),
    ("hades2.exe", "Hades II"),
    ("hollow_knight.exe", "Hollow Knight"),
    ("celeste.exe", "Celeste"),
    ("deadcells.exe", "Dead Cells"),
    ("undertale.exe", "Undertale"),
    ("deltarune.exe", "Deltarune"),
    ("flightsimulator.exe", "Microsoft Flight Simulator"),
    ("flightsimulator2024.exe", "Microsoft Flight Simulator 2024"),
    ("amtrucks.exe", "American Truck Simulator"),
    ("farmingsimulator2025game.exe", "Farming Simulator 25"),
    ("snowrunner.exe", "SnowRunner"),
    ("nba2k25.exe", "NBA 2K25"),
    ("nba2k26.exe", "NBA 2K26"),
    ("fc24.exe", "EA Sports FC 24"),
    ("efootball.exe", "eFootball"),
    ("acorigins.exe", "Assassin's Creed Origins"),
    ("acodyssey.exe", "Assassin's Creed Odyssey"),
    ("acmirage.exe", "Assassin's Creed Mirage"),
    ("farcry5.exe", "Far Cry 5"),
    ("farcry6.exe", "Far Cry 6"),
    ("watchdogs2.exe", "Watch Dogs 2"),
    ("thedivision2.exe", "The Division 2"),
    ("blackops3.exe", "Call of Duty: Black Ops III"),
    ("t6mp.exe", "Call of Duty: Black Ops II"),
    ("iw5mp.exe", "Call of Duty: Modern Warfare 3"),
    ("bf3.exe", "Battlefield 3"),
    ("bfh.exe", "Battlefield Hardline"),
    ("re3.exe", "Resident Evil 3"),
    ("re7.exe", "Resident Evil 7"),
    ("alanwake2.exe", "Alan Wake 2"),
    ("dead space.exe", "Dead Space"),
    ("beat saber.exe", "Beat Saber"),
    ("bladeandsorcery.exe", "Blade and Sorcery"),
    ("warhammer3.exe", "Total War: Warhammer III"),
    ("rome2.exe", "Total War: Rome II"),
    ("vermintide2.exe", "Warhammer: Vermintide 2"),
];

/// Folders that only hold games. The name of a game is the folder right inside.
const PLACES: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\gog games\\",
    "\\gog galaxy\\games\\",
    "\\xboxgames\\",
    "\\battle.net games\\",
    "\\rockstar games\\",
    "\\amazon games\\library\\",
    "\\itch\\apps\\",
    "\\games\\heroic\\",
];

/// Things in those folders that are not games.
const OTHERS: &[&str] = &[
    "launcher",
    "crash",
    "setup",
    "install",
    "wallpaper",
    "webhelper",
    "steam",
    "riotclient",
    "ubisoft",
    "upc.exe",
    "eadesktop",
    "battle.net",
    "galaxyclient",
    "redist",
    "easyanticheat",
    "beservice",
    "battleye",
    "soundpad",
    "blender",
    "obs64",
    "vtube",
    "aseprite",
    "rpcs3",
    "sharex",
    "directx",
    "socialclub",
    "unrealeditor",
    "fpsmonitor",
    "borderless",
    "lossless",
    "playnite",
    "updater",
    "benchmark helper",
    "srcds",
    "dedicatedserver",
    "reshade",
    "specialk",
    "vortex.exe",
    "modorganizer",
    "r2modman",
];

/// File names of programs that belong to the games with clips of their own.
fn key_of(name: &str) -> &str {
    match name {
        "Counter-Strike 2" => "cs2",
        "Rainbow Six Siege" => "siege",
        "Fortnite" => "fortnite",
        other => other,
    }
}

/// What a program is, going by its path and the title of its window.
fn recognize(path: &Path, title: &str, rules: &[GameRule]) -> Option<(String, String)> {
    let file = path.file_name()?.to_string_lossy().into_owned();
    let small = file.to_lowercase();
    if let Some(rule) = rules.iter().find(|r| r.program.eq_ignore_ascii_case(&file)) {
        let name = if rule.name.is_empty() {
            title.to_owned()
        } else {
            rule.name.clone()
        };
        return rule.record.then(|| (key_of(&name).to_owned(), name));
    }
    if let Some((_, name)) = KNOWN.iter().find(|(program, _)| *program == small) {
        return Some((key_of(name).to_owned(), (*name).to_owned()));
    }
    let names = ["Minecraft", "Lunar Client", "Badlion"];
    if small == "javaw.exe" && names.iter().any(|name| title.starts_with(name)) {
        return Some(("Minecraft".into(), "Minecraft".into()));
    }
    if small.ends_with("_gtaprocess.exe") {
        return Some(("FiveM".into(), "FiveM".into()));
    }
    let whole = path.to_string_lossy().into_owned();
    let low = whole.to_lowercase();
    if OTHERS.iter().any(|other| small.contains(other)) {
        return None;
    }
    let end = PLACES
        .iter()
        .find_map(|place| low.find(place).map(|at| at + place.len()))?;
    let name = whole.get(end..)?.split('\\').next()?.trim();
    // A program right in the folder has no folder of its own to be named after.
    let name = if name.eq_ignore_ascii_case(&file) {
        title
    } else {
        name
    };
    (!name.is_empty()).then(|| (name.to_owned(), name.to_owned()))
}

pub fn path_of(process: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut text = [0u16; 1024];
        let mut length = text.len() as u32;
        let found = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(text.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        found.ok()?;
        Some(String::from_utf16_lossy(&text[..length as usize]).into())
    }
}

/// The game that a window belongs to, if it is one.
pub fn game_of(window: HWND, settings: &Settings) -> Option<Game> {
    unsafe {
        if window.is_invalid() || !IsWindowVisible(window).as_bool() {
            return None;
        }
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if process == 0 || process == std::process::id() {
            return None;
        }
        let path = path_of(process)?;
        let mut title = [0u16; 256];
        let length = GetWindowTextW(window, &mut title) as usize;
        let title = String::from_utf16_lossy(&title[..length]);
        let (key, name) = recognize(&path, title.trim(), &settings.recording.games)?;
        // Splash screens and launchers come first. The game itself is larger.
        let mut area = RECT::default();
        GetClientRect(window, &mut area).ok()?;
        if area.right < 640 || area.bottom < 360 {
            return None;
        }
        let program = path.file_name()?.to_string_lossy().into_owned();
        Some(Game {
            window: window.0 as isize,
            process,
            program,
            key,
            name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(path: &str, title: &str, rules: &[GameRule]) -> Option<String> {
        recognize(Path::new(path), title, rules).map(|found| found.0)
    }

    #[test]
    fn tells_games_from_other_programs() {
        assert_eq!(
            name(
                r"D:\Steam\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe",
                "Counter-Strike 2",
                &[]
            )
            .as_deref(),
            Some("cs2")
        );
        assert_eq!(
            name(r"C:\Games\RainbowSix.exe", "", &[]).as_deref(),
            Some("siege")
        );
        assert_eq!(
            name(
                r"E:\SteamLibrary\steamapps\common\Some Indie Game\game.exe",
                "x",
                &[]
            )
            .as_deref(),
            Some("Some Indie Game")
        );
        assert_eq!(
            name(
                r"C:\Program Files\Epic Games\Nice Game\Binaries\Win64\Nice.exe",
                "x",
                &[]
            )
            .as_deref(),
            Some("Nice Game")
        );
        assert_eq!(
            name(
                r"C:\Program Files\Java\bin\javaw.exe",
                "Minecraft 1.21",
                &[]
            )
            .as_deref(),
            Some("Minecraft")
        );
        assert_eq!(
            name(r"C:\Program Files\Java\bin\javaw.exe", "Some tool", &[]),
            None
        );
        assert_eq!(
            name(
                r"D:\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe",
                "x",
                &[]
            ),
            None
        );
        assert_eq!(
            name(
                r"C:\Program Files\Epic Games\Launcher\Portal\EpicGamesLauncher.exe",
                "x",
                &[]
            ),
            None
        );
        assert_eq!(name(r"C:\Windows\explorer.exe", "Documents", &[]), None);
    }

    #[test]
    fn follows_the_rules_of_the_user() {
        let rule = |program: &str, record| GameRule {
            program: program.into(),
            name: "Mine".into(),
            record,
            ..Default::default()
        };
        assert_eq!(
            name(r"C:\Tools\MyGame.exe", "x", &[rule("mygame.exe", true)]).as_deref(),
            Some("Mine")
        );
        assert_eq!(name(r"C:\cs2.exe", "x", &[rule("cs2.exe", false)]), None);
    }

    #[test]
    fn known_games_are_there_once_in_small_letters() {
        for (at, (program, name)) in KNOWN.iter().enumerate() {
            assert_eq!(*program, program.to_lowercase());
            assert!(program.ends_with(".exe") && !name.is_empty(), "{program}");
            assert!(
                !KNOWN[..at].iter().any(|k| k.0 == *program),
                "{program} is there twice"
            );
        }
    }

    #[test]
    fn knows_folders_and_other_ways_to_start_a_game() {
        let java = r"C:\Java\bin\javaw.exe";
        assert_eq!(
            name(java, "Lunar Client 1.21", &[]).as_deref(),
            Some("Minecraft")
        );
        assert_eq!(
            name(r"D:\Games\Heroic\Hades\Hades.exe", "x", &[]).as_deref(),
            Some("Hades")
        );
        assert_eq!(name(r"D:\Games\Heroic\Hades\srcds.exe", "x", &[]), None);
    }
}
