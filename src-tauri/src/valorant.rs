//! Kills de Valorant, lus dans l'image comme le ferait un spectateur : le jeu ne les annonce nulle part et sa mémoire est
//! interdite. Dans la liste en haut à droite, une ligne du joueur a un liseré jaune, qui part de son portrait :
//! à gauche s'il tue, à droite s'il meurt.
use crate::recorder::{self, Shared, NO_WINDOW};
use crate::media::{self, Event};
use crate::win;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::AppHandle;

const EXE: &str = "VALORANT-Win64-Shipping.exe";
/// Zone de la liste, collée au bord droit, à 80 px du haut d'une image de 1080 px. Ses huit premières lignes.
const W: usize = 620;
const H: usize = 340;
const TOP: usize = 80;
const FPS: f64 = 4.0;
/// Une ligne reste environ 5 s à l'écran ; une fumée ou un flash peut la cacher un moment.
const ROW_LIFE: f64 = 7.0;

pub fn watch(app: &AppHandle, sh: &Arc<Shared>) {
    let (mut feed, mut rounds) = (Feed::default(), Rounds::new());
    let t0 = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let cfg = sh.cfg();
        // Au-delà de 1080p, lire l'écran en plus prend trop de puissance au jeu (mesuré en 4K, voir HANDOFF).
        // shortcut: pas de détection dans ce cas, à chercher dans la vidéo comme `gta.rs` si quelqu'un y joue en 1440p ou 4K.
        let Some((out, (x, y, w, h))) = sh.view(EXE).filter(|(_, a)| cfg.follows_games() && a.2 * a.3 <= 1920 * 1200) else {
            feed = Feed::default();
            continue;
        };
        let px = |v: usize| (v as i32 * h / 1080) & !1;
        let src = format!(
            "ddagrab=output_idx={out}:framerate={FPS}:draw_mouse=0:offset_x={}:offset_y={}:video_size={}x{}",
            x + w - px(W), y + px(TOP), px(W), px(H)
        );
        let mut c = media::ffmpeg(&cfg);
        c.args(["-f", "lavfi", "-i", &src, "-vf", &format!("hwdownload,format=bgra,scale={W}:{H}"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
        let Ok(mut child) = c.stdout(Stdio::piped()).creation_flags(NO_WINDOW | 0x4000).spawn() else { continue };
        let mut pipe = child.stdout.take().unwrap();
        let mut img = vec![0; W * H * 3];
        // S'arrête aussi quand le jeu change de résolution : la capture meurt, la boucle la relance.
        while pipe.read_exact(&mut img).is_ok() && sh.records(EXE) && sh.cfg().follows_games() {
            let t = t0.elapsed().as_secs_f64();
            if rounds.ended() {
                feed.round_end = t;
            }
            let (kills, died) = feed.step(t, rows(&img));
            let mut list = vec![(Event::Kill, 0.75); kills as usize]; // apparition de la ligne, puis deux images pour être sûr
            if died {
                list.push((Event::Death, 0.75));
            }
            // shortcut: pas d'assistance, aucune vidéo n'en montre une du joueur ; à ajouter dès qu'on en a.
            if !list.is_empty() && win::foreground().is_some_and(|f| f.exe.eq_ignore_ascii_case(EXE)) {
                recorder::game_events(app, sh, EXE, &list);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Lignes du joueur dans une image : bord gauche de chacun de ses kills, et s'il vient de mourir.
fn rows(img: &[u8]) -> (Vec<usize>, bool) {
    let at = |x: usize, y: usize| {
        let i = (y * W + x) * 3;
        (img[i] as i32, img[i + 1] as i32, img[i + 2] as i32)
    };
    let yellow = |x, y| {
        let (r, g, b) = at(x, y);
        r > 160 && g > 160 && (r - g).abs() < 45 && b < r.min(g) - 50
    };
    let red = |x, y| {
        let (r, g, b) = at(x, y);
        r > 140 && r > g + 60 && r > b + 50
    };
    let green = |x, y| {
        let (r, g, b) = at(x, y);
        g > 90 && g > r + 25 && g >= b
    };
    let (mut kills, mut died) = (vec![], false);
    for k in 0..8 {
        let (top, bottom) = (16 + 39 * k, 49 + 39 * k);
        // L'un des deux suffit : le portrait ou la compression d'une vidéo en cache parfois un.
        let edge = |x| (top - 1..=top + 1).chain(bottom - 1..=bottom + 1).any(|y| yellow(x, y));
        // Plus longue suite de colonnes au liseré jaune, trous de 3 px admis.
        let (mut best, mut run) = ((0, 0), None::<(usize, usize)>);
        for x in (0..W).filter(|&x| edge(x)) {
            let r = run.filter(|r| x - r.1 <= 4).map_or((x, x), |r| (r.0, x));
            if r.1 - r.0 > best.1 - best.0 {
                best = r;
            }
            run = Some(r);
        }
        let (a, b) = best;
        // Un décor jaune déborderait de la ligne.
        let outside = |y: usize| (a..b).filter(|&x| yellow(x, y)).count() * 2 > b - a;
        if b - a < 45 || outside(top - 4) || outside(bottom + 4) {
            continue;
        }
        // Vert puis rouge : le joueur tue un ennemi. Rouge puis vert : l'inverse.
        let reds: Vec<_> = (0..600).filter(|&x| red(x, top + 3)).collect();
        let greens: Vec<_> = (0..600).filter(|&x| green(x, top + 3)).collect();
        let count = |v: &[usize], from: usize, to: usize| v.iter().filter(|x| (from..to).contains(x)).count() >= 30;
        if b > 580 && count(&reds, 0, a) && count(&greens, a.saturating_sub(120), 600) {
            died = true;
        } else if b <= 580 && count(&reds, b, 600) && count(&greens, a, 600) {
            // Le bord du portrait, jaune sur toute sa hauteur : le liseré, lui, perd parfois ses premiers pixels.
            let full = |x: &usize| (top..=bottom).filter(|&y| yellow(*x, y)).count() > 16;
            kills.push((a.saturating_sub(40)..b).find(full).unwrap_or(a));
        }
    }
    (kills, died)
}

/// Suit la liste d'image en image pour ne compter chaque ligne qu'une fois.
#[derive(Default)]
struct Feed {
    prev: (Vec<usize>, bool),
    kills: Vec<(usize, f64)>,
    /// Dernière ligne de mort comptée.
    died: Option<f64>,
    /// Mort depuis : le jeu met alors en jaune les kills du coéquipier regardé.
    dead: Option<f64>,
    round_end: f64,
}

impl Feed {
    /// Nouveaux kills, et mort à l'instant ?
    fn step(&mut self, t: f64, now: (Vec<usize>, bool)) -> (u32, bool) {
        // shortcut: ranimé en cours de round, ses kills ne comptent plus jusqu'au suivant ; comparer le pseudo si ça gêne.
        if self.dead.is_some_and(|d| t - d > 150.0 || (self.round_end > d - 3.0 && t > self.round_end + 5.0)) {
            self.dead = None;
        }
        let n = fresh(&now.0, &self.prev.0, &mut self.kills, t);
        let died = now.1 && self.prev.1 && self.died.is_none_or(|d| t - d > ROW_LIFE);
        self.prev = now;
        let n = if self.dead.is_some() { 0 } else { n };
        if died {
            (self.dead, self.died) = (Some(t), Some(t));
        }
        (n, died)
    }
}

/// Lignes jamais comptées, vues deux images de suite. Une même ligne garde sa largeur, même quand la liste remonte.
fn fresh(now: &[usize], prev: &[usize], known: &mut Vec<(usize, f64)>, t: f64) -> u32 {
    let near = |a: usize, b: usize| a.abs_diff(b) <= 3;
    known.retain(|k| t - k.1 < ROW_LIFE);
    let (mut left, mut n) = (known.clone(), 0);
    for &x in now.iter().filter(|&&x| prev.iter().any(|&p| near(p, x))) {
        if let Some(i) = left.iter().position(|k| near(k.0, x)) {
            left.swap_remove(i);
        } else {
            known.push((x, t));
            n += 1;
        }
    }
    n
}

/// Fins de round, écrites par Valorant dans son journal.
struct Rounds {
    path: PathBuf,
    at: u64,
}

impl Rounds {
    fn new() -> Self {
        let path = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join(r"VALORANT\Saved\Logs\ShooterGame.log");
        let at = std::fs::metadata(&path).map_or(0, |m| m.len());
        Self { path, at }
    }

    /// Un round s'est-il terminé depuis le dernier appel ?
    fn ended(&mut self) -> bool {
        let Ok(mut f) = std::fs::File::open(&self.path) else { return false };
        let len = f.metadata().map_or(0, |m| m.len());
        if len < self.at {
            self.at = 0; // jeu relancé, journal neuf
        }
        let mut new = vec![];
        if len == self.at || f.seek(SeekFrom::Start(self.at)).is_err() || f.read_to_end(&mut new).is_err() {
            return false;
        }
        // Une ligne à moitié écrite attend le prochain passage.
        let end = new.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        self.at += end as u64;
        new[..end].windows(12).any(|w| w == b"OnRoundEnded")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ligne `k` de la liste, de `a` au bord droit : tueur vert ou rouge, liseré jaune à gauche, à droite ou absent.
    fn draw(img: &mut [u8], k: usize, a: usize, mine: bool, yellow: Option<bool>) {
        let (green, red) = ([100, 192, 165], [240, 88, 85]);
        for y in 16 + 39 * k..=49 + 39 * k {
            for x in a..600 {
                let left = x < (a + 600) / 2;
                let border = y < 18 + 39 * k || y > 47 + 39 * k;
                let c = match yellow {
                    Some(true) if x < a + 10 => [230, 232, 110],
                    Some(l) if border && (if l { x < a + 110 } else { x > 490 }) => [230, 232, 110],
                    _ => if left == mine { green } else { red },
                };
                img[(y * W + x) * 3..][..3].copy_from_slice(&c);
            }
        }
    }

    #[test]
    fn reads_rows() {
        let mut img = vec![40; W * H * 3];
        draw(&mut img, 0, 200, true, Some(true)); // mon kill
        draw(&mut img, 1, 150, true, None); // coéquipier
        draw(&mut img, 2, 180, false, None); // ennemi
        draw(&mut img, 3, 120, false, Some(false)); // ma mort
        draw(&mut img, 7, 90, true, Some(true));
        assert_eq!(rows(&img), (vec![200, 90], true));
        assert_eq!(rows(&[230, 232, 110].repeat(W * H)), (vec![], false), "décor jaune");
    }

    #[test]
    fn counts_once() {
        let mut f = Feed::default();
        let mut t = 0.0;
        let mut go = |f: &mut Feed, k: &[usize], d: bool, dt: f64| {
            t += dt;
            f.step(t, (k.to_vec(), d)).0
        };
        assert_eq!(go(&mut f, &[200], false, 0.25), 0, "une seule image");
        assert_eq!(go(&mut f, &[201], false, 0.25), 1);
        assert_eq!(go(&mut f, &[], false, 2.0), 0, "fumée");
        assert_eq!(go(&mut f, &[200], false, 0.25) + go(&mut f, &[200], false, 0.25), 0, "toujours la même");
        assert_eq!(go(&mut f, &[200, 200], false, 0.25), 1, "deux victimes, même largeur");
        assert_eq!(go(&mut f, &[90], true, 9.0) + go(&mut f, &[90], true, 0.25), 1, "échange : le kill compte");
        assert_eq!(go(&mut f, &[150], true, 0.25) + go(&mut f, &[150], true, 0.25), 0, "coéquipier regardé");
        f.round_end = 30.0;
        assert_eq!(go(&mut f, &[], false, 40.0) + go(&mut f, &[80], false, 0.25) + go(&mut f, &[80], false, 0.25), 1, "round suivant");
    }

    /// Vraies vidéos de Valorant : `set CLIPPY_VALO=dossier` puis `cargo test real_valorant -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_valorant() {
        let cfg = crate::config::Config::load();
        let mut files: Vec<_> = std::fs::read_dir(std::env::var("CLIPPY_VALO").unwrap()).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for p in files.iter().filter(|p| p.extension().is_some_and(|e| e == "mp4" || e == "webm")) {
            let vf = format!("fps={FPS},scale=-2:1080,crop={W}:{H}:in_w-{W}:{TOP}");
            let out = media::ffmpeg(&cfg).arg("-i").arg(p).args(["-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).stdout(Stdio::piped()).output().unwrap();
            let (mut f, mut log) = (Feed::default(), vec![]);
            for (i, img) in out.stdout.chunks_exact(W * H * 3).enumerate() {
                let t = i as f64 / FPS;
                let (n, died) = f.step(t, rows(img));
                for _ in 0..n {
                    log.push(format!("kill {t:.1}"));
                }
                if died {
                    log.push(format!("mort {t:.1}"));
                }
            }
            println!("{} : {}", p.file_name().unwrap().to_string_lossy(), log.join(", "));
        }
    }
}
