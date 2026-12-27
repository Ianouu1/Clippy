//! Clips automatiques sur les kills, d'après ce que les jeux annoncent eux-mêmes sur ce PC (rien n'est lu dans leur mémoire) :
//! League of Legends par son API locale, Counter-Strike 2 par sa « Game State Integration ». Valorant n'annonce rien : voir `valorant.rs`.
use crate::config::{data_dir, Config};
use crate::recorder::{self, Shared, NO_WINDOW};
use crate::{covers, valorant, win};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;

const LOL: &str = "League of Legends.exe";
const CS2: &str = "cs2.exe";
const PORT: u16 = 37591;
const CS2_FILE: &str = "gamestate_integration_clippy.cfg";

pub fn spawn(app: AppHandle, sh: Arc<Shared>) {
    setup_cs2(&sh.cfg());
    let (a, s) = (app.clone(), sh.clone());
    std::thread::spawn(move || lol_loop(&a, &s));
    let (a, s) = (app.clone(), sh.clone());
    std::thread::spawn(move || valorant::watch(&a, &s));
    std::thread::spawn(move || cs2_loop(&app, &sh));
}

fn lol_loop(app: &AppHandle, sh: &Arc<Shared>) {
    let curl = format!(r"{}\System32\curl.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
    let mut last = -1;
    loop {
        std::thread::sleep(Duration::from_secs(3));
        if !sh.cfg().auto_clips || !sh.records(LOL) {
            continue;
        }
        // -k : le jeu signe lui-même son certificat ; l'adresse ne sort pas du PC.
        let out = std::process::Command::new(&curl)
            .args(["-sk", "--max-time", "2"])
            .args(["activeplayername", "gamestats", "eventdata"].map(|p| format!("https://127.0.0.1:2999/liveclientdata/{p}")))
            .creation_flags(NO_WINDOW)
            .output();
        for ago in out.map(|o| lol_kills(&o.stdout, &mut last)).unwrap_or_default() {
            recorder::kill(app, sh, LOL, 1, ago);
        }
    }
}

/// Kills du joueur depuis le dernier passage, en secondes écoulées. `raw` : nom, partie et évènements à la suite ;
/// `last` : numéro du dernier évènement vu.
fn lol_kills(raw: &[u8], last: &mut i64) -> Vec<f64> {
    let v: Vec<Value> = serde_json::Deserializer::from_slice(raw).into_iter().map_while(Result::ok).collect();
    let [name, stats, events] = v.as_slice() else { return vec![] };
    let (Some(name), Some(now), Some(events)) = (name.as_str(), stats["gameTime"].as_f64(), events["Events"].as_array()) else { return vec![] };
    let id = |e: &Value| e["EventID"].as_i64().unwrap_or(-1);
    let top = events.iter().map(id).max().unwrap_or(-1);
    if top < *last {
        *last = -1; // nouvelle partie
    }
    // Le nom est donné avec son #TAG, les évènements ne l'ont pas toujours.
    let bare = |s: &str| s.split('#').next().unwrap_or_default().to_string();
    let kills = events
        .iter()
        .filter(|e| id(e) > *last && e["EventName"] == "ChampionKill" && e["KillerName"].as_str().is_some_and(|k| bare(k) == bare(name)))
        .filter_map(|e| Some(now - e["EventTime"].as_f64()?))
        .filter(|ago| *ago < 30.0) // enregistrement lancé en cours de partie : les anciens kills n'y sont pas
        .map(|ago| ago.max(0.0))
        .collect();
    *last = top;
    kills
}

fn cs2_loop(app: &AppHandle, sh: &Arc<Shared>) {
    let server = match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(s) => s,
        Err(e) => {
            recorder::log(&format!("clips automatiques CS2 impossibles : {e}"));
            return;
        }
    };
    let (key, mut last) = (key(), None);
    for c in server.incoming().flatten() {
        let Some(v) = read_post(c) else { continue };
        // La clé écarte ce qui ne vient pas du jeu (une page web peut aussi écrire à cette adresse).
        if v["auth"]["token"] != key.as_str() || !sh.cfg().auto_clips {
            continue;
        }
        let n = cs2_kills(&v, &mut last);
        if n > 0 {
            recorder::kill(app, sh, CS2, n, 0.0);
        }
    }
}

fn read_post(mut c: TcpStream) -> Option<Value> {
    c.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let (mut buf, mut part) = (vec![], [0u8; 4096]);
    let body = loop {
        let n = c.read(&mut part).ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&part[..n]);
        if buf.len() > 256 * 1024 {
            return None;
        }
        let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&buf[..at]).to_lowercase();
        let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:"))?.trim().parse().ok()?;
        if buf.len() >= at + 4 + len {
            break buf[at + 4..at + 4 + len].to_vec();
        }
    };
    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    serde_json::from_slice(&body).ok()
}

/// Kills du joueur depuis le message précédent. Mort, CS2 envoie les chiffres du joueur regardé : ils ne comptent pas.
fn cs2_kills(v: &Value, last: &mut Option<i64>) -> u32 {
    let (me, who) = (&v["provider"]["steamid"], &v["player"]["steamid"]);
    let Some(kills) = v["player"]["match_stats"]["kills"].as_i64().filter(|_| me.is_string() && me == who) else { return 0 };
    let before = last.replace(kills).unwrap_or(kills);
    // En match à mort, les kills s'enchaînent sans fin : ce serait un clip de toute la partie.
    if v["map"]["mode"] == "deathmatch" { 0 } else { (kills - before).max(0) as u32 }
}

/// Clé partagée avec CS2, tirée au hasard une fois.
fn key() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let file = data_dir().join("cs2-cle.txt");
    std::fs::read_to_string(&file).ok().filter(|k| k.len() == 32).unwrap_or_else(|| {
        let half = || RandomState::new().build_hasher().finish();
        let k = format!("{:016x}{:016x}", half(), half());
        let _ = std::fs::write(&file, &k);
        k
    })
}

/// Pose le fichier qui dit à CS2 de prévenir Clippy, ou l'enlève. CS2 le lit à son lancement.
pub fn setup_cs2(cfg: &Config) {
    let text = format!(
        "\"Clippy\"\n{{\n\t\"uri\" \"http://127.0.0.1:{PORT}/\"\n\t\"timeout\" \"1.0\"\n\t\"buffer\" \"0.1\"\n\t\"throttle\" \"0.5\"\n\t\"heartbeat\" \"60.0\"\n\
         \t\"auth\"\n\t{{\n\t\t\"token\" \"{}\"\n\t}}\n\t\"data\"\n\t{{\n\t\t\"provider\" \"1\"\n\t\t\"map\" \"1\"\n\t\t\"player_id\" \"1\"\n\t\t\"player_match_stats\" \"1\"\n\t}}\n}}\n",
        key()
    );
    for lib in win::steam_dir().map(|s| covers::steam_libraries(&s)).unwrap_or_default() {
        let dir = lib.join(r"steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg");
        let file = dir.join(CS2_FILE);
        if !cfg.auto_clips {
            let _ = std::fs::remove_file(file);
        } else if dir.is_dir() && std::fs::read_to_string(&file).ok().as_ref() != Some(&text) {
            let _ = std::fs::write(file, &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Format de la documentation de Riot (liveclientdata).
    #[test]
    fn league() {
        let kill = |id: i64, t: f64, who: &str| json!({ "EventID": id, "EventName": "ChampionKill", "EventTime": t, "KillerName": who, "VictimName": "x", "Assisters": [] });
        let raw = |now: f64, ev: Vec<Value>| format!("\"Riot Tuxedo#TXC1\"\n{}{}", json!({ "gameMode": "CLASSIC", "gameTime": now }), json!({ "Events": ev })).into_bytes();
        let mut last = -1;
        let mut ev = vec![json!({ "EventID": 0, "EventName": "GameStart", "EventTime": 0.03 }), kill(1, 10.0, "Riot Tuxedo"), kill(2, 98.0, "Riot Tuxedo"), kill(3, 99.0, "Autre")];
        assert_eq!(lol_kills(&raw(100.0, ev.clone()), &mut last), [2.0], "ni les anciens, ni ceux des autres");
        assert!(lol_kills(&raw(103.0, ev.clone()), &mut last).is_empty(), "déjà vus");
        ev.extend([kill(4, 104.0, "Riot Tuxedo#TXC1"), kill(5, 105.0, "Riot Tuxedo")]);
        assert_eq!(lol_kills(&raw(106.0, ev), &mut last), [2.0, 1.0]);
        assert_eq!(lol_kills(&raw(21.0, vec![kill(1, 20.0, "Riot Tuxedo")]), &mut last), [1.0], "nouvelle partie");
        assert!(lol_kills(b"", &mut last).is_empty() && last == 1, "jeu pas prêt");
    }

    #[test]
    fn counter_strike() {
        let msg = |who: &str, kills: i64, mode: &str| json!({ "provider": { "steamid": "7" }, "map": { "mode": mode }, "player": { "steamid": who, "match_stats": { "kills": kills } } });
        let mut last = None;
        let mut n = |who, kills, mode| cs2_kills(&msg(who, kills, mode), &mut last);
        assert_eq!(n("7", 5, "competitive"), 0, "Clippy lancé en cours de match");
        assert_eq!(n("7", 6, "competitive"), 1);
        assert_eq!(n("8", 20, "competitive"), 0, "joueur regardé une fois mort");
        assert_eq!(n("7", 8, "competitive"), 2);
        assert_eq!(n("7", 0, "competitive"), 0, "nouveau match");
        assert_eq!(n("7", 1, "deathmatch"), 0);
        assert_eq!(cs2_kills(&json!({ "provider": { "steamid": "7" } }), &mut last), 0, "menu du jeu");
    }

    #[test]
    fn post() {
        let s = TcpListener::bind("127.0.0.1:0").unwrap();
        let to = s.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut c = TcpStream::connect(to).unwrap();
            c.write_all(b"POST / HTTP/1.1\r\nContent-Length: 9\r\n\r\n{\"a\"").unwrap();
            std::thread::sleep(Duration::from_millis(50)); // coupé en deux envois
            c.write_all(b": 12}").unwrap();
            let mut r = String::new();
            c.read_to_string(&mut r).unwrap();
            r
        });
        assert_eq!(read_post(s.accept().unwrap().0), Some(json!({ "a": 12 })));
        assert!(t.join().unwrap().starts_with("HTTP/1.1 200"));
    }
}
