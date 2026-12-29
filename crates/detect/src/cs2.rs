//! Counter-Strike 2 can report the state of the own player to a program on the same PC. Valve
//! calls it Game State Integration. It is switched on by a small file in the game's folder.

use crate::{Happening, MatchInfo, SECOND, What, map_name};
use link::Outcome;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Name of the file in the game's folder for settings.
pub const FILE: &str = "gamestate_integration_recorder.cfg";
/// Tried first when a port is chosen.
const PORT: u16 = 38_573;
/// Longest message that is read. Real ones have about two thousand bytes.
const LONGEST: usize = 256 * 1024;

/// Where the game sends its messages, and the word that proves that they are from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub port: u16,
    pub token: String,
}

impl Address {
    /// A free port and a random word.
    pub fn new() -> Self {
        let free = |port: &u16| TcpListener::bind((Ipv4Addr::LOCALHOST, *port)).is_ok();
        let mut random = [0u8; 16];
        crate::places::fill_random(&mut random);
        Self {
            port: (PORT..PORT + 50).find(free).unwrap_or(PORT),
            token: random.iter().map(|b| format!("{b:02x}")).collect(),
        }
    }

    pub fn read(file: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(file).ok()?;
        let value = |key: &str| {
            text.lines().find_map(|line| {
                let mut parts = line.split('"').skip(1).step_by(2);
                (parts.next() == Some(key)).then(|| parts.next().map(str::to_owned))?
            })
        };
        let address = value("uri")?;
        let port = address.rsplit(':').next()?.trim_matches('/').parse().ok()?;
        Some(Self {
            port,
            token: value("token")?,
        })
    }

    /// The whole file, as the game wants it.
    fn text(&self) -> String {
        let data = [
            "provider",
            "map",
            "round",
            "player_id",
            "player_state",
            "player_weapons",
            "player_match_stats",
        ]
        .map(|name| format!("        \"{name}\" \"1\"\n"))
        .concat();
        format!(
            "\"Clip recorder\"\n{{\n    \"uri\" \"http://127.0.0.1:{}/\"\n    \"timeout\" \"2.0\"\n    \
             \"buffer\" \"0.0\"\n    \"throttle\" \"0.0\"\n    \"heartbeat\" \"20.0\"\n    \
             \"auth\"\n    {{\n        \"token\" \"{}\"\n    }}\n    \
             \"data\"\n    {{\n{data}    }}\n}}\n",
            self.port, self.token
        )
    }
}

impl Default for Address {
    fn default() -> Self {
        Self::new()
    }
}

/// Puts the file into the game's folder for settings. The game reads it when it starts.
pub fn connect(folder: &Path) -> std::io::Result<()> {
    let file = folder.join(FILE);
    if Address::read(&file).is_some() {
        return Ok(());
    }
    std::fs::write(file, Address::new().text())
}

/// Takes the file away again.
pub fn disconnect(folder: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(folder.join(FILE)) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The file that belongs to a running game, from the place of its program.
pub fn file_beside(program: &Path) -> Option<PathBuf> {
    // ...\game\bin\win64\cs2.exe
    let game = program.parent()?.parent()?.parent()?;
    Some(game.join("csgo").join("cfg").join(FILE))
}

/// What the game has just reported.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// Another match. In some modes there are no rounds.
    Begins { rounds: bool, deathmatch: bool },
    /// More is known about the match.
    Match(MatchInfo),
    Happened(Happening),
    /// The own player is out, or the round is over.
    Quiet,
    RoundOver,
    RoundBegins,
    /// Back in the menu.
    Left,
}

// ---------------------------------------------------------------- reading messages

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    provider: Provider,
    map: Option<Map>,
    round: Option<Round>,
    player: Option<Player>,
    auth: Auth,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Provider {
    steamid: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Auth {
    token: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Map {
    mode: String,
    name: String,
    phase: String,
    round: u32,
    team_ct: Team,
    team_t: Team,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Team {
    score: u32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Round {
    phase: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Player {
    steamid: String,
    team: String,
    activity: String,
    state: Option<PlayerState>,
    weapons: HashMap<String, Weapon>,
    match_stats: Option<Stats>,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct PlayerState {
    health: i32,
    round_kills: i32,
    round_killhs: i32,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct Stats {
    kills: i32,
    mvps: i32,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Weapon {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    state: String,
    ammo_clip: Option<i32>,
    ammo_reserve: Option<i32>,
}

/// Follows a game from message to message.
#[derive(Default)]
pub struct Listener {
    token: String,
    map: String,
    mode: String,
    phase: String,
    round_phase: String,
    round: Option<u32>,
    played: u32,
    team: String,
    told: MatchInfo,
    /// The own player in the message before this one, unless it was about someone else.
    last: Option<(PlayerState, Stats)>,
    mvps: Option<i32>,
    hands: Hands,
}

impl Listener {
    pub fn new(token: String) -> Self {
        Self {
            token,
            ..Self::default()
        }
    }

    /// Takes a message. `None` if it is not from the game.
    pub fn hear(&mut self, text: &[u8], now: i64) -> Option<Vec<News>> {
        let value: Value = serde_json::from_slice(text).ok()?;
        let message = Message::deserialize(&value).ok()?;
        if message.auth.token != self.token {
            return None;
        }
        let mut news = Vec::new();
        let Some(map) = &message.map else {
            if !self.map.is_empty() {
                *self = Self::new(std::mem::take(&mut self.token));
                news.push(News::Left);
            }
            return Some(news);
        };
        self.follow_match(map, &mut news);
        let own = message
            .player
            .as_ref()
            .filter(|p| p.steamid == message.provider.steamid && p.activity != "menu");
        if let Some(player) = own {
            if !player.team.is_empty() {
                self.team.clone_from(&player.team);
            }
            // Nothing counts while everybody is still warming up.
            if map.phase == "warmup" {
                (self.last, self.mvps) = (None, None);
            } else {
                self.follow_player(player, now, &mut news);
            }
        } else {
            self.last = None;
        }
        self.follow_round(message.round.as_ref(), map, &mut news);
        self.tell(map, &mut news);
        Some(news)
    }

    fn follow_match(&mut self, map: &Map, news: &mut Vec<News>) {
        let played = map.team_ct.score + map.team_t.score;
        let again = self.phase == "gameover" && map.phase != "gameover" || played < self.played;
        if map.name != self.map || map.mode != self.mode || again {
            let token = std::mem::take(&mut self.token);
            *self = Self::new(token);
            self.map.clone_from(&map.name);
            self.mode.clone_from(&map.mode);
            let deathmatch = matches!(
                map.mode.as_str(),
                "deathmatch" | "gungameprogressive" | "gungametrbomb" | "training"
            );
            news.push(News::Begins {
                rounds: !deathmatch && map.mode != "custom",
                deathmatch,
            });
        }
        self.played = played;
        self.phase.clone_from(&map.phase);
    }

    fn follow_player(&mut self, player: &Player, now: i64, news: &mut Vec<News>) {
        let state = player.state.unwrap_or_default();
        let stats = player.match_stats.unwrap_or_default();
        self.hands.follow(&player.weapons, now);
        if let Some((state_before, stats_before)) = self.last {
            let round = state.round_kills - state_before.round_kills;
            // The count starts again with every round.
            let kills = if player.state.is_some() && round >= 0 {
                round
            } else {
                stats.kills - stats_before.kills
            };
            let heads = state.round_killhs - state_before.round_killhs;
            for n in 0..kills.clamp(0, 5) {
                let what = What::Kill {
                    headshot: n < heads,
                    weapon: self.hands.weapon(now),
                };
                news.push(News::Happened(Happening { time: now, what }));
            }
            if state_before.health > 0 && state.health <= 0 && player.state.is_some() {
                let what = What::Death;
                news.push(News::Happened(Happening { time: now, what }));
                news.push(News::Quiet);
            }
        }
        if let Some(before) = self.mvps.replace(stats.mvps)
            && stats.mvps > before
        {
            let what = What::Mvp;
            news.push(News::Happened(Happening { time: now, what }));
        }
        self.last = Some((state, stats));
    }

    fn follow_round(&mut self, round: Option<&Round>, map: &Map, news: &mut Vec<News>) {
        let phase = round.map_or("", |r| r.phase.as_str());
        // While a round runs, this is how many have been played before it.
        if matches!(phase, "freezetime" | "live") {
            self.round = Some(map.round + 1);
        }
        let over = phase == "over" || map.phase == "gameover";
        let was_over = self.round_phase == "over";
        if over && !was_over {
            news.push(News::RoundOver);
        } else if was_over && matches!(phase, "freezetime" | "live") {
            // First, because what this message brings belongs to the new round.
            news.insert(0, News::RoundBegins);
        }
        // Between two rounds, there can be messages without any.
        if over {
            self.round_phase = "over".into();
        } else if !phase.is_empty() {
            self.round_phase = phase.into();
        }
    }

    /// Tells what is known about the match if it is something else than before.
    fn tell(&mut self, map: &Map, news: &mut Vec<News>) {
        let score = match self.team.as_str() {
            "CT" => Some((map.team_ct.score, map.team_t.score)),
            "T" => Some((map.team_t.score, map.team_ct.score)),
            _ => None,
        };
        let outcome = score.filter(|_| map.phase == "gameover").map(|(own, other)| {
            match own.cmp(&other) {
                std::cmp::Ordering::Greater => Outcome::Won,
                std::cmp::Ordering::Less => Outcome::Lost,
                std::cmp::Ordering::Equal => Outcome::Draw,
            }
        });
        let deathmatch = self.mode == "deathmatch" || self.mode == "gungameprogressive";
        let info = MatchInfo {
            map: Some(map_name(&map.name)),
            score: score.filter(|_| !deathmatch),
            outcome: outcome.filter(|_| !deathmatch),
            round: self.round.filter(|_| !deathmatch),
            place: None,
        };
        if info != self.told {
            self.told = info.clone();
            news.push(News::Match(info));
        }
    }
}

/// What the player holds and has used. The game does not say what a kill was made with.
#[derive(Default)]
struct Hands {
    weapons: Vec<Weapon>,
    active: Option<Weapon>,
    since: i64,
    shot: Option<(String, i64)>,
    thrown: Option<(String, i64)>,
}

impl Hands {
    fn follow(&mut self, now_held: &HashMap<String, Weapon>, now: i64) {
        if now_held.is_empty() {
            return;
        }
        for before in &self.weapons {
            let after = now_held.values().find(|w| w.name == before.name);
            let used = |a: Option<i32>, b: Option<i32>| a.zip(b).is_some_and(|(a, b)| b < a);
            if before.kind == "Grenade" {
                let gone = after.is_none_or(|w| used(before.ammo_reserve, w.ammo_reserve));
                let harmful = matches!(
                    before.name.as_str(),
                    "weapon_hegrenade" | "weapon_molotov" | "weapon_incgrenade"
                );
                if gone && harmful {
                    self.thrown = Some((before.name.clone(), now));
                }
            } else if after.is_some_and(|w| used(before.ammo_clip, w.ammo_clip)) {
                self.shot = Some((before.name.clone(), now));
            }
        }
        let active = now_held.values().find(|w| w.state != "holstered");
        if active.map(|w| &w.name) != self.active.as_ref().map(|w| &w.name) {
            (self.active, self.since) = (active.cloned(), now);
        }
        self.weapons = now_held.values().cloned().collect();
    }

    /// The most likely weapon of a kill right now.
    fn weapon(&self, now: i64) -> Option<String> {
        let within = |used: &Option<(String, i64)>, time: i64| {
            used.as_ref()
                .filter(|(_, at)| now - at <= time)
                .map(|(name, at)| (name.clone(), *at))
        };
        let blade = self.active.as_ref().is_some_and(|w| w.kind == "Knife");
        let fire = within(&self.thrown, 9 * SECOND);
        if blade && fire.is_none() && now - self.since > SECOND * 3 / 10 {
            return Some("Knife".into());
        }
        if let Some((name, _)) = within(&self.shot, SECOND * 3 / 2) {
            return Some(weapon_name(&name));
        }
        if let Some((name, _)) = fire {
            return Some(weapon_name(&name));
        }
        let active = self.active.as_ref().filter(|w| w.kind != "Knife")?;
        Some(weapon_name(&active.name))
    }
}

/// The name that the game shows for a weapon.
fn weapon_name(raw: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("ak47", "AK-47"),
        ("m4a1", "M4A4"),
        ("m4a1_silencer", "M4A1-S"),
        ("awp", "AWP"),
        ("deagle", "Desert Eagle"),
        ("usp_silencer", "USP-S"),
        ("glock", "Glock-18"),
        ("hkp2000", "P2000"),
        ("p250", "P250"),
        ("fiveseven", "Five-SeveN"),
        ("tec9", "Tec-9"),
        ("cz75a", "CZ75-Auto"),
        ("elite", "Dual Berettas"),
        ("revolver", "R8 Revolver"),
        ("famas", "FAMAS"),
        ("galilar", "Galil AR"),
        ("aug", "AUG"),
        ("sg556", "SG 553"),
        ("ssg08", "SSG 08"),
        ("scar20", "SCAR-20"),
        ("g3sg1", "G3SG1"),
        ("mac10", "MAC-10"),
        ("mp9", "MP9"),
        ("mp7", "MP7"),
        ("mp5sd", "MP5-SD"),
        ("ump45", "UMP-45"),
        ("p90", "P90"),
        ("bizon", "PP-Bizon"),
        ("nova", "Nova"),
        ("xm1014", "XM1014"),
        ("mag7", "MAG-7"),
        ("sawedoff", "Sawed-Off"),
        ("m249", "M249"),
        ("negev", "Negev"),
        ("taser", "Zeus"),
        ("hegrenade", "HE Grenade"),
        ("molotov", "Molotov"),
        ("incgrenade", "Incendiary Grenade"),
    ];
    let plain = raw.strip_prefix("weapon_").unwrap_or(raw);
    NAMES.iter().find(|n| n.0 == plain).map_or_else(
        || plain.replace('_', " ").to_uppercase(),
        |n| n.1.to_owned(),
    )
}

// ---------------------------------------------------------------- receiving messages

struct Inner {
    stop: AtomicBool,
    open: AtomicUsize,
    listener: Mutex<Listener>,
    give: Box<dyn Fn(Vec<News>) + Send + Sync>,
    clock: fn() -> i64,
}

/// Waits for messages of the game, only from this PC.
pub struct Server {
    inner: Arc<Inner>,
    address: SocketAddr,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// `give` gets what is new, on another thread. `clock` is the performance counter.
    pub fn start(
        address: &Address,
        clock: fn() -> i64,
        give: impl Fn(Vec<News>) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, address.port))?;
        let own = socket.local_addr()?;
        let inner = Arc::new(Inner {
            stop: AtomicBool::new(false),
            open: AtomicUsize::new(0),
            listener: Mutex::new(Listener::new(address.token.clone())),
            give: Box::new(give),
            clock,
        });
        let shared = inner.clone();
        let thread = std::thread::Builder::new()
            .name("cs2".into())
            .stack_size(64 * 1024)
            .spawn(move || accept(&socket, &shared))?;
        Ok(Self {
            inner,
            address: own,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        // Wakes the thread that waits for a connection.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(200));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn accept(socket: &TcpListener, inner: &Arc<Inner>) {
    for connection in socket.incoming() {
        if inner.stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(connection) = connection else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        // The game needs one or two.
        if inner.open.fetch_add(1, Ordering::Relaxed) >= 6 {
            inner.open.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let own = inner.clone();
        let started = std::thread::Builder::new()
            .name("cs2 message".into())
            .stack_size(160 * 1024)
            .spawn(move || {
                let _ = converse(connection, &own);
                own.open.fetch_sub(1, Ordering::Relaxed);
            });
        if started.is_err() {
            inner.open.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// Reads messages until the game closes the connection.
fn converse(mut connection: TcpStream, inner: &Inner) -> std::io::Result<()> {
    connection.set_read_timeout(Some(Duration::from_secs(1)))?;
    connection.set_nodelay(true)?;
    let mut held: Vec<u8> = Vec::new();
    let mut part = [0u8; 4096];
    let mut quiet = 0;
    loop {
        while let Some((head, length)) = whole(&held)? {
            if held.len() < head + length {
                break;
            }
            let body = &held[head..head + length];
            let news = inner
                .listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .hear(body, (inner.clock)());
            connection.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")?;
            if let Some(news) = news {
                // Also without anything new: it shows that the game is connected.
                (inner.give)(news);
            }
            held.drain(..head + length);
        }
        match connection.read(&mut part) {
            Ok(0) => return Ok(()),
            Ok(count) => {
                quiet = 0;
                held.extend_from_slice(&part[..count]);
            }
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                quiet += 1;
                if quiet > 90 || inner.stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
            }
            Err(error) => return Err(error),
        }
    }
}

/// Lengths of the head and the body of the first message, once its head is complete.
fn whole(held: &[u8]) -> std::io::Result<Option<(usize, usize)>> {
    let Some(end) = held.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if held.len() > 16 * 1024 {
            Err(ErrorKind::InvalidData.into())
        } else {
            Ok(None)
        };
    };
    let head = String::from_utf8_lossy(&held[..end]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0);
    if length > LONGEST {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Some((end + 4, length)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::mpsc::channel;

    const ME: &str = "76561190000000001";

    /// A message with a player in the middle of a round.
    fn message(change: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut value = json!({
            "provider": {"name": "Counter-Strike: Global Offensive", "appid": 730, "steamid": ME},
            "map": {"mode": "competitive", "name": "de_mirage", "phase": "live", "round": 6,
                    "team_ct": {"score": 4}, "team_t": {"score": 2}},
            "round": {"phase": "live"},
            "player": {"steamid": ME, "team": "CT", "activity": "playing",
                "state": {"health": 100, "round_kills": 0, "round_killhs": 0},
                "weapons": {
                    "weapon_0": {"name": "weapon_knife", "type": "Knife", "state": "holstered"},
                    "weapon_1": {"name": "weapon_m4a1_silencer", "type": "Rifle",
                                 "ammo_clip": 20, "ammo_reserve": 80, "state": "active"}},
                "match_stats": {"kills": 5, "mvps": 1}},
            "auth": {"token": "word"}
        });
        change(&mut value);
        value.to_string().into_bytes()
    }

    fn kills(news: &[News]) -> Vec<(bool, Option<&str>)> {
        news.iter()
            .filter_map(|n| match n {
                News::Happened(Happening {
                    what: What::Kill { headshot, weapon },
                    ..
                }) => Some((*headshot, weapon.as_deref())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hears_the_own_kills() {
        let mut game = Listener::new("word".into());
        let first = game.hear(&message(|_| {}), 0).unwrap();
        assert_eq!(
            first[0],
            News::Begins {
                rounds: true,
                deathmatch: false
            }
        );
        let info = MatchInfo {
            map: Some("Mirage".into()),
            score: Some((4, 2)),
            outcome: None,
            round: Some(7),
            place: None,
        };
        assert_eq!(first[1], News::Match(info));
        let news = game.hear(
            &message(|v| {
                v["player"]["state"]["round_kills"] = 1.into();
                v["player"]["state"]["round_killhs"] = 1.into();
                v["player"]["weapons"]["weapon_1"]["ammo_clip"] = 17.into();
            }),
            SECOND,
        );
        assert_eq!(kills(&news.unwrap()), [(true, Some("M4A1-S"))]);
        // Two with one bullet, one of them in the head.
        let news = game.hear(
            &message(|v| {
                v["player"]["state"]["round_kills"] = 3.into();
                v["player"]["state"]["round_killhs"] = 2.into();
                v["player"]["weapons"]["weapon_1"]["ammo_clip"] = 16.into();
            }),
            2 * SECOND,
        );
        assert_eq!(kills(&news.unwrap()).len(), 2);
    }

    #[test]
    fn ignores_others() {
        let mut game = Listener::new("word".into());
        assert!(
            game.hear(&message(|v| v["auth"]["token"] = "wrong".into()), 0)
                .is_none(),
            "only the game knows the word"
        );
        game.hear(&message(|_| {}), 0);
        // Out, and watching someone who has more kills.
        let news = game.hear(
            &message(|v| {
                v["player"]["steamid"] = "76561190000000002".into();
                v["player"]["state"]["round_kills"] = 4.into();
            }),
            SECOND,
        );
        assert!(kills(&news.unwrap()).is_empty());
        // The first message after that cannot be compared with anything.
        let news = game.hear(
            &message(|v| v["player"]["state"]["round_kills"] = 2.into()),
            2 * SECOND,
        );
        assert!(kills(&news.unwrap()).is_empty());
    }

    #[test]
    fn warming_up_does_not_count() {
        let mut game = Listener::new("word".into());
        for kills_so_far in 0..3 {
            let news = game.hear(
                &message(|v| {
                    v["map"]["phase"] = "warmup".into();
                    v["player"]["state"]["round_kills"] = kills_so_far.into();
                }),
                SECOND * i64::from(kills_so_far),
            );
            assert!(kills(&news.unwrap()).is_empty());
        }
    }

    #[test]
    fn knows_the_knife_from_a_gun() {
        let knife = |v: &mut Value| {
            v["player"]["weapons"]["weapon_0"]["state"] = "active".into();
            v["player"]["weapons"]["weapon_1"]["state"] = "holstered".into();
        };
        let mut game = Listener::new("word".into());
        game.hear(&message(|_| {}), 0);
        game.hear(&message(knife), SECOND);
        let news = game.hear(
            &message(|v| {
                knife(v);
                v["player"]["state"]["round_kills"] = 1.into();
            }),
            3 * SECOND,
        );
        assert_eq!(kills(&news.unwrap()), [(false, Some("Knife"))]);
        // The gun was fired, and the knife is out right after.
        let mut game = Listener::new("word".into());
        game.hear(&message(|_| {}), 0);
        let news = game.hear(
            &message(|v| {
                knife(v);
                v["player"]["weapons"]["weapon_1"]["ammo_clip"] = 19.into();
                v["player"]["state"]["round_kills"] = 1.into();
            }),
            SECOND,
        );
        assert_eq!(kills(&news.unwrap()), [(false, Some("M4A1-S"))]);
    }

    #[test]
    fn a_grenade_kills_a_little_later() {
        let mut game = Listener::new("word".into());
        let grenade = json!({"name": "weapon_molotov", "type": "Grenade", "ammo_reserve": 1,
                             "state": "holstered"});
        game.hear(
            &message(|v| v["player"]["weapons"]["weapon_2"] = grenade),
            0,
        );
        game.hear(&message(|_| {}), SECOND);
        let news = game.hear(
            &message(|v| v["player"]["state"]["round_kills"] = 1.into()),
            6 * SECOND,
        );
        assert_eq!(kills(&news.unwrap()), [(false, Some("Molotov"))]);
    }

    #[test]
    fn follows_rounds_and_the_end() {
        let mut game = Listener::new("word".into());
        game.hear(&message(|_| {}), 0);
        let over = game
            .hear(
                &message(|v| {
                    v["round"] = json!({"phase": "over", "win_team": "CT"});
                    v["map"]["round"] = 7.into();
                    v["map"]["team_ct"]["score"] = 5.into();
                    v["player"]["match_stats"]["mvps"] = 2.into();
                }),
                SECOND,
            )
            .unwrap();
        assert!(over.contains(&News::RoundOver));
        assert!(over.contains(&News::Happened(Happening {
            time: SECOND,
            what: What::Mvp
        })));
        let Some(News::Match(info)) = over.last() else {
            panic!("the score has changed");
        };
        assert_eq!((info.score, info.round), (Some((5, 2)), Some(7)));
        // The other side now, with the same score, and then the end.
        let end = game
            .hear(
                &message(|v| {
                    v["map"]["phase"] = "gameover".into();
                    v["map"]["team_t"]["score"] = 13.into();
                    v["map"]["team_ct"]["score"] = 9.into();
                    v["player"]["team"] = "T".into();
                }),
                2 * SECOND,
            )
            .unwrap();
        let Some(News::Match(info)) = end.last() else {
            panic!("the match has ended");
        };
        assert_eq!(
            (info.score, info.outcome),
            (Some((13, 9)), Some(Outcome::Won))
        );
        // Another match on the same map.
        let next = game.hear(
            &message(|v| {
                v["map"]["phase"] = "warmup".into();
                v["map"]["team_ct"]["score"] = 0.into();
                v["map"]["team_t"]["score"] = 0.into();
            }),
            3 * SECOND,
        );
        assert!(matches!(next.unwrap()[0], News::Begins { .. }));
        let menu = game.hear(
            br#"{"provider":{},"player":{"activity":"menu"},"auth":{"token":"word"}}"#,
            4 * SECOND,
        );
        assert_eq!(menu.unwrap(), [News::Left]);
    }

    #[test]
    fn dying_is_noticed_once() {
        let mut game = Listener::new("word".into());
        game.hear(&message(|_| {}), 0);
        let dead = message(|v| v["player"]["state"]["health"] = 0.into());
        let news = game.hear(&dead, SECOND).unwrap();
        assert!(news.contains(&News::Quiet));
        assert!(game.hear(&dead, 2 * SECOND).unwrap().is_empty());
    }

    #[test]
    fn talks_with_the_game() {
        let (send, news) = channel();
        let address = Address {
            port: 0,
            token: "word".into(),
        };
        let server = Server::start(&address, || 5, move |n| drop(send.send(n))).unwrap();
        let mut game = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
        let body = message(|_| {});
        // Two messages over one connection, the first in several pieces.
        let head = format!("POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n", body.len());
        let whole = [head.as_bytes(), &body[..]].concat();
        for piece in whole.chunks(500) {
            game.write_all(piece).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        game.write_all(&whole).unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(news.recv_timeout(wait).unwrap().len(), 2);
        assert!(news.recv_timeout(wait).unwrap().is_empty());
        let mut answer = [0u8; 15];
        game.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"HTTP/1.1 200 OK");
        drop(server);
    }

    #[test]
    fn the_file_can_be_read_back() {
        let folder = std::env::temp_dir().join(format!("cs2-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        connect(&folder).unwrap();
        let address = Address::read(&folder.join(FILE)).unwrap();
        assert_eq!(address.token.len(), 32);
        // A second time, everything stays the way it is.
        connect(&folder).unwrap();
        assert_eq!(Address::read(&folder.join(FILE)).unwrap(), address);
        disconnect(&folder).unwrap();
        disconnect(&folder).unwrap();
        assert!(std::fs::remove_dir(&folder).is_ok());
    }

    #[test]
    fn finds_the_file_of_a_running_game() {
        let program = Path::new("D:\\Games\\Counter-Strike\\game\\bin\\win64\\cs2.exe");
        let file = file_beside(program).unwrap();
        assert_eq!(
            file,
            Path::new("D:\\Games\\Counter-Strike\\game\\csgo\\cfg").join(FILE)
        );
    }
}
