//! Enregistrement : ffmpeg capture l'écran (DXGI, sur GPU) et encode en AV1 matériel ; le son arrive par stdin
//! (4 pistes, voir audio.rs). Sortie double : la session complète + un tampon circulaire de segments de 4 s
//! qui sert aux clips instantanés sans relire la session.
use crate::audio::{self, Audio};
use crate::config::Config;
use crate::{media, win};
use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

pub const NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL: u32 = 0x0000_4000;
const SEGMENT: f64 = 4.0;
/// Place libre exigée pour démarrer tout seul, et celle sous laquelle on arrête proprement (et refuse tout démarrage).
/// Disque plein, ffmpeg meurt et tout repartirait en boucle ; l'écart évite de redémarrer aussitôt arrêté.
const FREE_START: u64 = 3 << 30;
pub const FREE_STOP: u64 = 1 << 30;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Pending,
    Busy,
    Done,
}

struct Range {
    start: f64,
    end: f64,
    state: State,
    /// Clip automatique : nombre de kills dedans (0 = demandé à la main).
    kills: u32,
}

/// Clip automatique : gardé avant le premier kill et après le dernier.
const KILL_BEFORE: f64 = 15.0;
const KILL_AFTER: f64 = 10.0;

/// Range un kill arrivé à `t` : rend l'indice d'un nouveau clip à couper, ou None s'il allonge le précédent.
fn add_kill(ranges: &mut Vec<Range>, t: f64, now: f64) -> Option<usize> {
    // `instant_clip` attend KILL_BEFORE de plus avant de couper : d'ici là, deux clips se chevaucheraient.
    if let Some(r) = ranges.iter_mut().rev().find(|r| r.kills > 0).filter(|r| r.state == State::Busy && now < r.end + KILL_BEFORE) {
        r.end = r.end.max(t + KILL_AFTER);
        r.kills += 1;
        return None;
    }
    ranges.push(Range { start: (t - KILL_BEFORE).max(0.0), end: t + KILL_AFTER, state: State::Busy, kills: 1 });
    Some(ranges.len() - 1)
}

fn clip_name(game: &str, kills: u32) -> String {
    let what = match kills { 0 => "clip".into(), 1 => "1 kill".into(), n => format!("{n} kills") };
    format!("{game} {what} {}", win::local_stamp())
}

pub struct Rec {
    child: Child,
    audio: Option<Audio>,
    tracks: Arc<Mutex<Vec<String>>>,
    pub path: PathBuf,
    /// Début de la vidéo (fixé par la pompe audio quand ffmpeg démarre).
    t0: Arc<OnceLock<Instant>>,
    spawned: Instant,
    since: u64,
    markers: Vec<f64>,
    events: Vec<(f64, media::Event)>,
    ranges: Arc<Mutex<Vec<Range>>>,
    open_clip: Option<f64>,
    ended: Arc<AtomicBool>,
    /// None = enregistrement manuel (arrêté seulement à la main).
    pid: Option<u32>,
    game: String,
    /// Fenêtre suivie et écran capturé ; `moved_to` = nouvel écran vu une fois (on attend confirmation).
    fg: win::Foreground,
    moved_to: Option<windows::Win32::Foundation::RECT>,
    /// Copie du jeu que ffmpeg filme : doit vivre aussi longtemps que lui.
    mirror: Option<win::Mirror>,
    /// ffmpeg filme une fenêtre (ou sa copie), pas l'écran.
    by_window: bool,
    /// Micro choisi absent au départ : celui par défaut est enregistré.
    mic_missing: bool,
}

impl Rec {
    fn now(&self) -> f64 {
        self.t0.get().unwrap_or(&self.spawned).elapsed().as_secs_f64()
    }

    /// Bandeau en jeu : début (`rec`) ou fin d'enregistrement.
    fn overlay(&self, app: &AppHandle, cfg: &Config, rec: bool) {
        if !cfg.overlay {
            return;
        }
        if rec {
            let sub = if self.mic_missing { "Micro choisi absent : micro par défaut" } else { &self.game };
            crate::overlay::show(app, self.fg.monitor, "rec", "Enregistrement", sub);
        } else {
            let n = self.markers.len();
            let mk = match n { 0 => String::new(), 1 => " · 1 repère".into(), n => format!(" · {n} repères") };
            crate::overlay::show(app, self.fg.monitor, "end", "Enregistrement terminé", &format!("{} · {}{mk}", self.game, hms(self.now())));
        }
    }

    /// Bandeau court : repère posé, clip demandé.
    fn flash(&self, app: &AppHandle, cfg: &Config, kind: &str, title: &str, sub: &str) {
        if cfg.overlay {
            crate::overlay::show(app, self.fg.monitor, kind, title, sub);
        }
    }

    /// `duration` : durée lue dans la vidéo (None : pas encore finie, ou illisible).
    fn save_meta(&self, complete: bool, duration: Option<f64>) {
        let tracks = self.tracks.lock().unwrap().clone();
        // Clips instantanés : leurs passages comptent comme clippés (ceux encore en attente sont coupés en fin de session).
        let clipped = self.ranges.lock().unwrap().iter().map(|r| (r.start, r.end)).collect();
        let estimate = if complete { self.now() } else { 0.0 };
        media::edit_meta(&self.path, |m| {
            (m.duration, m.probed) = (duration.unwrap_or(estimate), duration.is_some());
            (m.markers, m.game, m.tracks) = (self.markers.clone(), self.game.clone(), tracks);
            (m.events, m.clipped, m.complete) = (self.events.clone(), clipped, complete);
        });
    }
}

pub struct Shared {
    pub cfg: Mutex<Config>,
    pub rec: Mutex<Option<Rec>>,
    /// Jeu arrêté à la main : on ne le relance pas automatiquement, mais « Reprendre » le relance.
    ignored: Mutex<Option<win::Foreground>>,
    /// Pause close avec « Arrêter » : le jeu reste ignoré tant qu'il tourne, mais n'est plus affiché ni repris.
    dismissed: AtomicBool,
    /// Dernier jeu / dernière fenêtre vus au premier plan : cible du bouton Enregistrer cliqué depuis Clippy.
    last: Mutex<(Option<win::Foreground>, Option<win::Foreground>)>,
    pub hotkey_thread: AtomicU32,
    /// Raccourcis refusés par Windows (déjà pris par un autre logiciel).
    pub taken_keys: Mutex<Vec<String>>,
    /// Sessions en train d'être finalisées en arrière-plan.
    pub finishing: AtomicU32,
}

#[derive(Serialize, Clone)]
pub struct Status {
    recording: bool,
    game: Option<String>,
    since: Option<u64>,
    manual: bool,
    /// Jeu en pause (arrêté à la main, toujours lancé).
    paused: Option<String>,
}

impl Shared {
    pub fn new(cfg: Config) -> Arc<Shared> {
        Arc::new(Shared { cfg: Mutex::new(cfg), rec: Mutex::new(None), ignored: Mutex::new(None), dismissed: AtomicBool::new(false), last: Mutex::new((None, None)), hotkey_thread: AtomicU32::new(0), taken_keys: Mutex::default(), finishing: AtomicU32::new(0) })
    }

    /// Un jeu a été arrêté à la main et tourne encore.
    pub fn paused(&self) -> bool {
        self.ignored.lock().unwrap().as_ref().is_some_and(|f| f.pid != std::process::id())
    }

    pub fn cfg(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }

    pub fn status(&self) -> Status {
        match &*self.rec.lock().unwrap() {
            Some(r) => Status { recording: true, game: Some(r.game.clone()), since: Some(r.since), manual: r.pid.is_none(), paused: None },
            None => {
                let paused = self.ignored.lock().unwrap().as_ref().filter(|f| f.pid != std::process::id() && !self.dismissed.load(Ordering::Relaxed)).map(|f| game_name(&f.exe));
                Status { recording: false, game: None, since: None, manual: false, paused }
            }
        }
    }

    /// Ce programme est-il en train d'être enregistré ?
    pub fn records(&self, exe: &str) -> bool {
        self.rec.lock().unwrap().as_ref().is_some_and(|r| r.fg.exe.eq_ignore_ascii_case(exe))
    }

    /// Où ce programme enregistré s'affiche : écran et zone de cet écran (x, y, largeur, hauteur).
    pub fn view(&self, exe: &str) -> Option<(u32, (i32, i32, i32, i32))> {
        let rec = self.rec.lock().unwrap();
        let f = rec.as_ref().map(|r| &r.fg).filter(|f| f.exe.eq_ignore_ascii_case(exe))?;
        let m = f.monitor;
        let area = if f.fullscreen { None } else { win::window_area_on(f.hwnd, m) };
        Some((win::output_index(m), area.unwrap_or((0, 0, m.right - m.left, m.bottom - m.top))))
    }

    pub fn recording_path(&self) -> Option<PathBuf> {
        self.rec.lock().unwrap().as_ref().map(|r| r.path.clone())
    }
}

/// Ajoute une ligne à `clippy.log`, sauf si c'est la même que la précédente ; dit si elle est nouvelle.
pub fn log(msg: &str) -> bool {
    use std::io::Write;
    static LAST: Mutex<String> = Mutex::new(String::new());
    let mut last = LAST.lock().unwrap();
    if *last == msg {
        return false;
    }
    *last = msg.to_string();
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(crate::config::data_dir().join("clippy.log")) {
        let _ = writeln!(f, "{} {msg}", win::local_stamp());
    }
    true
}

/// Démarrage automatique raté : prévient une seule fois, les essais suivants restent muets.
fn start_failed(app: &AppHandle, cfg: &Config, mon: windows::Win32::Foundation::RECT, e: &std::io::Error) {
    if !log(&format!("démarrage impossible : {e}")) {
        return;
    }
    if cfg.overlay {
        let why = match e.to_string() {
            s if s == HDR => "HDR : ffmpeg trop ancien",
            s if s == FULL => "Disque presque plein",
            _ => "Capture de l'écran impossible",
        };
        crate::overlay::show(app, mon, "end", "Pas d'enregistrement", why);
    }
    if cfg.sounds {
        win::play(win::Sound::Error, cfg.sound_volume);
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Fil des raccourcis + boucle de détection (un coup d'œil toutes les 2 s) + réparation des sessions interrompues.
pub fn spawn(app: AppHandle, sh: Arc<Shared>) {
    {
        let (sh, app) = (sh.clone(), app.clone());
        std::thread::spawn(move || {
            let keys = || {
                let c = sh.cfg();
                [c.marker_hotkey, c.clip_hotkey, c.record_hotkey, c.clip_end_hotkey, c.menu_hotkey, c.shot_hotkey]
            };
            win::hotkey_loop(keys, |id| on_hotkey(&app, &sh, id), |k| hotkeys_taken(&app, &sh, k), &sh.hotkey_thread);
        });
    }
    {
        let (sh, app) = (sh.clone(), app.clone());
        std::thread::spawn(move || {
            let cfg = sh.cfg();
            let n = media::repair_all(&cfg) + media::fix_durations(&cfg);
            if n + media::cleanup(&cfg, &sh.recording_path().into_iter().collect::<Vec<_>>()) > 0 {
                let _ = app.emit("media-changed", ());
            }
        });
    }
    std::thread::spawn(move || {
        let mut candidate: Option<u32> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            tick(&app, &sh, &mut candidate);
        }
    });
}

/// Prévient une fois quand un raccourci est déjà pris, et tient la liste à jour pour les Réglages.
fn hotkeys_taken(app: &AppHandle, sh: &Shared, keys: Vec<String>) {
    let old = std::mem::replace(&mut *sh.taken_keys.lock().unwrap(), keys.clone());
    let _ = app.emit("taken-keys", &keys);
    if keys.is_empty() || keys == old {
        return;
    }
    log(&format!("raccourcis déjà pris : {}", keys.join(", ")));
    if sh.cfg().overlay {
        if let Some(s) = win::screens().first() {
            crate::overlay::show(app, s.rect, "end", "Raccourci déjà pris", &keys.join(", "));
        }
    }
}

/// Finalise une session en arrière-plan : la détection continue, la partie suivante démarre sans attendre.
fn finish_later(app: &AppHandle, sh: &Arc<Shared>, rec: Rec) {
    sh.finishing.fetch_add(1, Ordering::SeqCst);
    let (app, sh) = (app.clone(), sh.clone());
    std::thread::spawn(move || {
        finish(&app, &sh, rec);
        sh.finishing.fetch_sub(1, Ordering::SeqCst);
    });
}

fn tick(app: &AppHandle, sh: &Arc<Shared>, candidate: &mut Option<u32>) {
    let cfg = sh.cfg();
    let mut guard = sh.rec.lock().unwrap();
    if let Some(rec) = guard.as_mut() {
        // ffmpeg mort (changement de mode d'affichage, pilote…) : on clôt, la boucle relance une nouvelle partie.
        let died = matches!(rec.child.try_wait(), Ok(Some(_)));
        let game_gone = rec.pid.is_some_and(|p| !win::process_alive(p));
        // Copie d'une fenêtre choisie : une fois la fenêtre fermée, il n'y aurait plus que du noir.
        let window_gone = rec.pid.is_none() && rec.mirror.is_some() && !win::window_exists(rec.fg.hwnd);
        // Le disque de cette session : le dossier a pu changer dans les Réglages depuis le début.
        let full = rec.path.parent().and_then(win::free_space).is_some_and(|b| b < FREE_STOP);
        if died || game_gone || window_gone || full {
            let rec = guard.take().unwrap();
            drop(guard);
            // Capture tombée en pleine partie : reprise au prochain coup d'œil (sauf si elle tombe aussitôt, à chaque fois).
            if died && !game_gone && !full && rec.now() > 10.0 {
                *candidate = rec.pid;
            }
            let why = if game_gone { "jeu fermé".into() } else if window_gone { "fenêtre fermée".into() } else if full { FULL.into() } else { format!("ffmpeg arrêté : {}", std::fs::read_to_string(crate::config::data_dir().join("ffmpeg.log")).unwrap_or_default().trim()) };
            log(&format!("fin de {} ({why})", rec.path.display()));
            if full && !game_gone {
                // Ici plutôt qu'au prochain essai : une fenêtre choisie à la main n'en a pas, l'arrêt resterait sans raison.
                start_failed(app, &cfg, rec.fg.monitor, &std::io::Error::other(FULL));
            } else {
                rec.overlay(app, &cfg, false);
            }
            let _ = app.emit("status", sh.status());
            finish_later(app, sh, rec);
            return;
        }
        // Le jeu a changé d'écran (ex. écran -> télé) : nouvelle capture sur le bon écran, deux fois de suite pour ignorer un glissé.
        let now_on = rec.pid.and_then(|_| win::window_monitor(rec.fg.hwnd)).filter(|m| *m != rec.fg.monitor);
        // Le jeu a changé de fenêtre (écran de lancement puis jeu) : l'ancienne ne donnerait plus que du noir.
        let new_window = win::foreground().filter(|f| Some(f.pid) == rec.pid && f.hwnd != rec.fg.hwnd && !win::window_shown(rec.fg.hwnd));
        // Commencé en fenêtre, passé en plein écran : sinon l'image garderait la petite taille du départ.
        // shortcut: une fenêtre seulement agrandie garde la taille du départ, à revoir si un jeu démarre en tout petit.
        let went_full = win::foreground().filter(|f| rec.pid.is_some() && rec.by_window && !rec.fg.fullscreen && !is_big(&rec.fg.monitor) && f.hwnd == rec.fg.hwnd && f.fullscreen);
        let new_window = new_window.or(went_full);
        if let (Some(f), false) = (&new_window, rec.by_window) {
            rec.fg.hwnd = f.hwnd; // écran filmé en entier : on suit juste la nouvelle fenêtre
            return;
        }
        if new_window.is_some() || (now_on.is_some() && now_on == rec.moved_to) {
            let fg = new_window.unwrap_or_else(|| win::Foreground { monitor: now_on.unwrap(), ..rec.fg.clone() });
            match start(&cfg, &fg, rec.pid, false) {
                Ok(new) => {
                    let old = std::mem::replace(rec, new);
                    drop(guard);
                    let _ = app.emit("media-changed", ());
                    finish_later(app, sh, old);
                }
                Err(e) => start_failed(app, &cfg, fg.monitor, &e),
            }
        } else {
            rec.moved_to = now_on;
        }
        return;
    }
    let fg = win::foreground();
    if let Some(f) = &fg {
        let mut last = sh.last.lock().unwrap();
        if win::is_game(f, &cfg) {
            last.0 = Some(f.clone());
        }
        last.1 = Some(f.clone());
    }
    let ignored = sh.ignored.lock().unwrap().as_ref().map(|f| f.pid);
    match fg.filter(|f| win::is_game(f, &cfg) && Some(f.pid) != ignored) {
        // Deux coups d'œil d'affilée sur le même jeu : évite de démarrer sur un plein écran furtif.
        Some(f) if *candidate == Some(f.pid) => {
            *candidate = None;
            let room = win::free_space(&cfg.sessions_dir()).is_none_or(|b| b >= FREE_START);
            match if room { start(&cfg, &f, Some(f.pid), false) } else { Err(std::io::Error::other(FULL)) } {
                Ok(rec) => {
                    rec.overlay(app, &cfg, true);
                    *guard = Some(rec);
                    drop(guard);
                    if cfg.sounds {
                        win::play(win::Sound::Start, cfg.sound_volume);
                    }
                    let _ = app.emit("status", sh.status());
                    let _ = app.emit("media-changed", ());
                }
                Err(e) => start_failed(app, &cfg, f.monitor, &e),
            }
        }
        Some(f) => *candidate = Some(f.pid),
        None => *candidate = None,
    }
    if ignored.is_some_and(|p| !win::process_alive(p)) {
        *sh.ignored.lock().unwrap() = None;
        // Pas sh.status() : le verrou de rec peut encore être tenu ici (et rec est vide).
        let _ = app.emit("status", Status { recording: false, game: None, since: None, manual: false, paused: None });
    }
}

pub fn on_hotkey(app: &AppHandle, sh: &Arc<Shared>, id: i32) {
    if id == win::HOTKEY_MENU {
        return crate::menu::toggle(app, sh);
    }
    if id == win::HOTKEY_SHOT {
        let (app, sh) = (app.clone(), sh.clone());
        std::thread::spawn(move || screenshot(&app, &sh));
        return;
    }
    let cfg = sh.cfg();
    if id == win::HOTKEY_RECORD {
        let _ = toggle(app, sh);
        return;
    }
    let mut guard = sh.rec.lock().unwrap();
    let Some(rec) = guard.as_mut() else {
        if cfg.sounds {
            win::play(win::Sound::Error, cfg.sound_volume);
        }
        return;
    };
    let t = rec.now();
    let startstop = cfg.clip_mode == "startstop";
    if id == win::HOTKEY_CLIP_END && (!startstop || rec.open_clip.is_none()) {
        if cfg.sounds {
            win::play(win::Sound::Error, cfg.sound_volume);
        }
        return;
    }
    let range = if id == win::HOTKEY_MARKER {
        rec.markers.push(t);
        rec.save_meta(false, None);
        let n = rec.markers.len();
        rec.flash(app, &cfg, "mk", "Repère posé", &format!("{} · {}", hms(t), if n == 1 { "1er repère".into() } else { format!("{n}e repère") }));
        None
    } else if startstop {
        let separate_end = !cfg.clip_end_hotkey.is_empty();
        match rec.open_clip {
            // Touche de début (ou touche unique sans clip ouvert) : (re)démarre le clip avec le pré-roll.
            None => {
                rec.open_clip = Some((t - cfg.clip_preroll).max(0.0));
                rec.flash(app, &cfg, "clip", "Clip commencé", &hms(t));
                None
            }
            Some(_) if separate_end && id == win::HOTKEY_CLIP => {
                rec.open_clip = Some((t - cfg.clip_preroll).max(0.0));
                rec.flash(app, &cfg, "clip", "Clip recommencé", &hms(t));
                None
            }
            Some(s) => {
                rec.open_clip = None;
                rec.flash(app, &cfg, "clip", "Clip enregistré", &format!("{} s", (t - s).round()));
                Some((s, t))
            }
        }
    } else {
        rec.flash(app, &cfg, "clip", "Clip enregistré", &format!("{} s", (cfg.clip_before + cfg.clip_after).round()));
        Some(((t - cfg.clip_before).max(0.0), t + cfg.clip_after))
    };
    if let Some((start, end)) = range {
        let mut ranges = rec.ranges.lock().unwrap();
        ranges.push(Range { start, end, state: State::Busy, kills: 0 });
        let idx = ranges.len() - 1;
        drop(ranges);
        cut_later(app, &cfg, rec, idx);
    }
    if cfg.sounds {
        win::play(win::Sound::Mark, cfg.sound_volume);
    }
}

fn cut_later(app: &AppHandle, cfg: &Config, rec: &Rec, idx: usize) {
    let (app, cfg, path, game) = (app.clone(), cfg.clone(), rec.path.clone(), rec.game.clone());
    let (ranges, tracks, ended, mon) = (rec.ranges.clone(), rec.tracks.clone(), rec.ended.clone(), rec.fg.monitor);
    std::thread::spawn(move || instant_clip(&app, &cfg, &path, &game, &ranges, &tracks, idx, &ended, mon));
}

/// Ce qui vient d'arriver au joueur dans `exe` (auto.rs), et depuis combien de secondes. Les kills qui s'enchaînent font un clip.
/// Ni son ni bandeau : le joueur est en plein combat.
pub fn game_events(app: &AppHandle, sh: &Shared, exe: &str, list: &[(media::Event, f64)]) {
    if list.is_empty() {
        return;
    }
    let cfg = sh.cfg();
    let mut guard = sh.rec.lock().unwrap();
    let Some(rec) = guard.as_mut().filter(|r| r.fg.exe.eq_ignore_ascii_case(exe)) else { return };
    let now = rec.now();
    for &(kind, ago) in list {
        let t = (now - ago).max(0.0);
        if cfg.game_events {
            rec.events.push((t, kind));
        }
        if cfg.auto_clips && kind == media::Event::Kill {
            let new = add_kill(&mut rec.ranges.lock().unwrap(), t, now);
            if let Some(idx) = new {
                cut_later(app, &cfg, rec, idx);
            }
        }
    }
    rec.save_meta(false, None);
}

/// Capture de l'écran actif, ou de la seule fenêtre d'un jeu qui n'est pas en plein écran.
fn screenshot(app: &AppHandle, sh: &Shared) {
    let (cfg, fg) = (sh.cfg(), win::foreground());
    let Some(mon) = fg.as_ref().map(|f| f.monitor).or_else(|| win::screens().first().map(|s| s.rect)) else { return };
    let game = fg.as_ref().map_or_else(|| "Écran".into(), |f| game_name(&f.exe));
    let area = fg.filter(|f| !f.fullscreen && win::is_game(f, &cfg)).and_then(|f| win::window_area_on(f.hwnd, f.monitor));
    let crop = area.map(|(x, y, w, h)| format!(":offset_x={x}:offset_y={y}:video_size={w}x{h}")).unwrap_or_default();
    let res = media::grab(&cfg, &format!("ddagrab=output_idx={}:framerate=30:draw_mouse=0{crop}", win::output_index(mon)), &game);
    if cfg.sounds {
        win::play(if res.is_ok() { win::Sound::Mark } else { win::Sound::Error }, cfg.sound_volume);
    }
    match res {
        Ok(png) => {
            media::copy_file_to_clipboard(&png);
            if cfg.overlay {
                crate::overlay::show(app, mon, "clip", "Capture d'écran", "Copiée");
            }
        }
        Err(e) => {
            log(&format!("capture d'écran ratée : {e}"));
            crate::overlay::show(app, mon, "end", "Capture d'écran ratée", "");
        }
    }
}

fn hms(t: f64) -> String {
    let d = t as u64;
    if d >= 3600 { format!("{}:{:02}:{:02}", d / 3600, d / 60 % 60, d % 60) } else { format!("{}:{:02}", d / 60, d % 60) }
}

/// « Arrêter » sur un jeu en pause : fin de la pause sans reprise.
pub fn dismiss_pause(sh: &Shared) -> Status {
    sh.dismissed.store(true, Ordering::Relaxed);
    sh.status()
}

pub fn toggle(app: &AppHandle, sh: &Arc<Shared>) -> Result<Status, String> {
    // Verrou gardé pendant le démarrage : sinon la détection automatique en lance un deuxième, que plus rien n'arrête.
    let mut guard = sh.rec.lock().unwrap();
    let stopping = guard.is_some();
    let mut res = Ok(());
    match guard.take() {
        Some(rec) => {
            drop(guard);
            // Arrêt à la main : on ne relance pas automatiquement ce jeu tant qu'il tourne.
            log(&format!("fin de {} (arrêt à la main)", rec.path.display()));
            sh.dismissed.store(false, Ordering::Relaxed);
            *sh.ignored.lock().unwrap() = if rec.pid.is_some() { Some(rec.fg.clone()) } else { win::foreground() };
            rec.overlay(app, &sh.cfg(), false);
            finish_later(app, sh, rec);
        }
        None => {
            let cfg = sh.cfg();
            let alive = |f: &win::Foreground| win::process_alive(f.pid);
            // Pause close avec « Arrêter » : on ne reprend pas ce jeu, il reste ignoré jusqu'à sa fermeture.
            let paused = if sh.dismissed.load(Ordering::Relaxed) { None } else { sh.ignored.lock().unwrap().take().filter(|f| f.pid != std::process::id() && alive(f)) };
            let (last_game, last_any) = sh.last.lock().unwrap().clone();
            // Cible : jeu en pause, sinon fenêtre au premier plan (raccourci en jeu), sinon (clic depuis Clippy,
            // qui est alors au premier plan) le dernier jeu vu, puis la dernière fenêtre vue.
            let target = paused.map(|f| (f, true)).or_else(|| win::foreground().map(|f| (f, false)))
                .or_else(|| last_game.filter(alive).map(|f| (f, true)))
                .or_else(|| last_any.filter(alive).map(|f| (f, false)));
            res = match target {
                Some((mut f, auto)) => {
                    f.monitor = win::window_monitor(f.hwnd).unwrap_or(f.monitor);
                    let pid = (auto || win::is_game(&f, &cfg)).then_some(f.pid);
                    start(&cfg, &f, pid, false)
                        .map(|rec| {
                            rec.overlay(app, &cfg, true);
                            *guard = Some(rec);
                        })
                        .map_err(start_error)
                }
                None => Err("Aucun jeu trouvé : lance ton jeu, puis réessaie (ou utilise le raccourci en jeu).".into()),
            };
            drop(guard);
        }
    }
    let cfg = sh.cfg();
    if cfg.sounds {
        let sound = match (&res, stopping) {
            (Err(_), _) => win::Sound::Error,
            (Ok(_), true) => win::Sound::Stop,
            (Ok(_), false) => win::Sound::Start,
        };
        win::play(sound, cfg.sound_volume);
    }
    let st = sh.status();
    let _ = app.emit("status", st.clone());
    let _ = app.emit("media-changed", ());
    res.map(|_| st)
}

/// Un tampon par session : deux captures peuvent se chevaucher une seconde lors d'un changement d'écran.
fn ring_name(session: &Path) -> String {
    format!("ring {}", session.file_stem().unwrap_or_default().to_string_lossy())
}

fn ring_dir(session: &Path) -> PathBuf {
    session.parent().unwrap_or(Path::new(".")).join(".clippy").join(ring_name(session))
}

pub fn game_name(exe: &str) -> String {
    // Crochets, apostrophe droite et % ont un sens dans les noms de fichiers donnés à ffmpeg : il refusait de démarrer.
    match media::clean_name(exe.trim_end_matches(".exe").trim_end_matches(".EXE")).replace(['[', ']', '%'], "").replace('\'', "’") {
        g if g.is_empty() => "Jeu".to_string(),
        g => nice_name(g),
    }
}

/// Nom affiché quand celui du programme ne ressemble pas au jeu. Appliqué aussi aux anciennes vidéos (`read_meta`).
pub fn nice_name(g: String) -> String {
    match g.to_lowercase().as_str() {
        "robloxplayerbeta" => "Roblox".into(),
        "explorer" => "Explorateur".into(),
        "claude" => "Claude".into(),
        l if l.starts_with("godot_v") => "Godot".into(),
        _ => g,
    }
}

/// Enregistrement manuel d'une source choisie : `screen` (indice d'écran) ou `window` (HWND). Coupe l'enregistrement en cours.
pub fn record_source(app: &AppHandle, sh: &Arc<Shared>, kind: &str, id: i64) -> Result<Status, String> {
    let fg = match kind {
        "screen" => win::screens().into_iter().find(|s| s.idx as i64 == id).map(|s| win::Foreground {
            hwnd: 0,
            pid: 0,
            exe: format!("Écran {}", s.idx + 1),
            monitor: s.rect,
            fullscreen: false,
        }),
        _ => win::describe(windows::Win32::Foundation::HWND(id as isize as *mut _)),
    }
    .ok_or("Cet écran ou cette fenêtre n'existe plus.")?;
    let cfg = sh.cfg();
    let mut guard = sh.rec.lock().unwrap(); // gardé jusqu'au bout, comme dans `toggle`
    if let Some(old) = guard.take() {
        finish_later(app, sh, old);
    }
    if kind == "window" {
        win::bring_front(fg.hwnd);
    }
    let rec = start(&cfg, &fg, None, kind == "window").map_err(start_error)?;
    rec.overlay(app, &cfg, true);
    *guard = Some(rec);
    drop(guard);
    if cfg.sounds {
        win::play(win::Sound::Start, cfg.sound_volume);
    }
    let st = sh.status();
    let _ = app.emit("status", st.clone());
    let _ = app.emit("media-changed", ());
    Ok(st)
}

fn start_error(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "ffmpeg introuvable : installe-le (winget install Gyan.FFmpeg) ou indique son chemin dans Réglages > Système.".into()
    } else {
        format!("Démarrage impossible : {e}")
    }
}

/// `big` : plus de 1080p, NVENC en réglage léger (en 4K avec GTA, p5 sature l'encodeur et la vidéo prend du retard).
/// Encodeurs vidéo essayés dans l'ordre ; le premier qui marche avec la source est gardé (une seule fois par source).
fn encoder_candidates(cfg: &Config, big: bool) -> Vec<Vec<String>> {
    let q = cfg.quality.to_string();
    let enc = |pre: &str| {
        let mut a: Vec<&str> = if pre.is_empty() { vec![] } else { vec!["-filter:v", pre] };
        // Qualité constante, plafonnée pour les scènes très chargées. Mesuré sur GTA : CQ 34 ≈ 10 Mb/s, VMAF 88.
        let (preset, tune) = if big { ("p1", "ll") } else { ("p5", "hq") };
        a.extend(["-c:v", "av1_nvenc", "-preset", preset, "-tune", tune, "-rc", "vbr", "-cq", &q, "-b:v", "0", "-maxrate", "20M", "-bufsize", "40M"]);
        a.into_iter().map(String::from).collect::<Vec<_>>()
    };
    let own = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // H.264 n'a pas la même échelle : CQ 34 en AV1 ≈ CQ 24 en H.264 à l'œil.
    let qh = cfg.quality.saturating_sub(10).max(1).to_string();
    // Couleurs BT.709 déclarées : sinon le flux se dit RVB (gbr) et la lecture dans Clippy vire au violet.
    const QSV: &str = "hwmap=derive_device=qsv,format=qsv,vpp_qsv=format=nv12:out_color_matrix=bt709:out_color_primaries=bt709:out_color_transfer=bt709:out_range=tv";
    let mut all = vec![
        // Cas normal : la carte qui affiche l'écran encode elle-même, l'image reste sur le GPU.
        enc(""),
        // AMD RX 7000+ : AV1 sur la carte, sans copie.
        // shortcut: débit fixe pour AMF (pas testé sur une carte AMD), à passer en qualité constante si quelqu'un en a une.
        own(&["-c:v", "av1_amf", "-usage", "lowlatency", "-quality", "balanced", "-rc", "vbr_peak", "-b:v", "10M", "-maxrate", "20M"]),
        // Puce Intel (portables, la plupart des PC Intel) : VP9 sans copie, le jeu garde toute la carte graphique.
        own(&["-filter:v", QSV, "-c:v", "vp9_qsv", "-low_power", "1", "-global_quality:v", &q]),
        // Cartes sans AV1 (GTX 10/16, RTX 20/30, RX 5000/6000) : H.264 matériel, en .mkv (le .webm ne l'accepte pas).
        own(&["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", &qh, "-b:v", "0", "-maxrate", "30M", "-bufsize", "60M"]),
        own(&["-c:v", "h264_amf", "-usage", "lowlatency", "-quality", "balanced", "-rc", "vbr_peak", "-b:v", "15M", "-maxrate", "30M"]),
        own(&["-filter:v", QSV, "-c:v", "h264_qsv", "-global_quality:v", &qh]),
        // Écran sur une carte, encodeur sur l'autre : copie de l'image par la mémoire.
        enc("hwdownload,format=bgra"),
        own(&["-filter:v", "hwdownload,format=bgra", "-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", &qh, "-b:v", "0", "-maxrate", "30M"]),
        // Dernier recours, sans encodeur matériel : processeur, le plus léger possible (≈ 1 à 2 cœurs en 1080p60).
        own(&["-filter:v", "hwdownload,format=bgra,format=yuv420p", "-c:v", "libx264", "-preset", "superfast", "-crf", &qh]),
    ];
    // L'encodeur choisi dans les Réglages d'abord (tri stable) ; s'il refuse la source, les autres prennent le relais.
    all.sort_by_key(|a| !a.contains(&cfg.encoder));
    all
}

/// Conteneur de la session selon l'encodeur retenu : (extension, format ffmpeg).
fn container(video: &[String]) -> (&'static str, &'static str) {
    if video.iter().any(|a| a.contains("264")) { ("mkv", "matroska") } else { ("webm", "webm") }
}

const FULL: &str = "le disque des vidéos est presque plein";
const HDR: &str = "l'écran est en HDR et ce ffmpeg est trop ancien pour le capturer : installe la version 9.1 ou coupe le HDR";

/// L'écran donne-t-il des images 8 bits maintenant ? Pas en HDR avec un vieux ffmpeg (6.0), ni pendant un changement de mode d'affichage.
fn check_screen(cfg: &Config, src: &str) -> std::io::Result<()> {
    try_ffmpeg(cfg, src, &["-c:v".into(), "wrapped_avframe".into()]).map_err(|e| {
        if e.to_string().contains("output format unavailable") { std::io::Error::other(HDR) } else { e }
    })
}

/// Quelques images de `src` avec ces arguments ; l'erreur porte le message de ffmpeg.
fn try_ffmpeg(cfg: &Config, src: &str, args: &[String]) -> std::io::Result<()> {
    let mut child = Command::new(&cfg.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", src])
        .args(args)
        .args(["-frames:v", "3", "-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()?;
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(8) {
        if let Ok(Some(st)) = child.try_wait() {
            if st.success() {
                return Ok(());
            }
            let mut e = String::new();
            let _ = std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut e);
            return Err(std::io::Error::other(e.trim().to_string()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    Err(std::io::Error::other("ffmpeg ne répond pas"))
}

/// Arguments vidéo (filtre + encodeur) qui marchent pour cette source. `key` regroupe les sources équivalentes.
fn video_args(cfg: &Config, src: &str, key: &str, big: bool) -> Vec<String> {
    static CHOSEN: Mutex<Vec<(String, usize)>> = Mutex::new(vec![]);
    let mut chosen = CHOSEN.lock().unwrap();
    let key = format!("{key} {} {}", cfg.encoder, cfg.quality);
    let all = encoder_candidates(cfg, big);
    if let Some((_, i)) = chosen.iter().find(|c| c.0 == key) {
        return all[*i].clone();
    }
    // Rien ne marche : premier choix, sans le retenir (l'écran changeait peut-être de mode).
    let Some(i) = (0..all.len()).find(|&i| try_ffmpeg(cfg, src, &all[i]).is_ok()) else { return all[0].clone() };
    chosen.push((key, i));
    all[i].clone()
}

/// Essaie les encodeurs sur l'écran principal au lancement, pour que le premier enregistrement démarre sans attendre.
pub fn warm_up(cfg: Config) {
    std::thread::spawn(move || {
        let src = format!("ddagrab=output_idx=0:framerate={}", cfg.fps);
        video_args(&cfg, &src, &src, false);
    });
}

fn is_big(m: &windows::Win32::Foundation::RECT) -> bool {
    (m.right - m.left) * (m.bottom - m.top) > 1920 * 1200
}

fn start(cfg: &Config, fg: &win::Foreground, pid: Option<u32>, window: bool) -> std::io::Result<Rec> {
    let game = game_name(&fg.exe);
    let dir = cfg.sessions_dir();
    if win::free_space(&dir).is_some_and(|b| b < FREE_STOP) {
        return Err(std::io::Error::other(FULL));
    }
    let idx = win::output_index(fg.monitor);
    // Fenêtre : Windows Graphics Capture (suit la fenêtre même cachée par une autre), dimensions arrondies au pair.
    let screen = format!("ddagrab=output_idx={idx}:framerate={}", cfg.fps);
    // Jeu en fenêtre : elle seule, pas le Bureau autour. Au-delà de 1080p, `game_window` s'en charge déjà.
    let window = window || (pid.is_some() && !fg.fullscreen && !is_big(&fg.monitor));
    let area = window.then(|| win::window_area_on(fg.hwnd, fg.monitor)).flatten();
    let m = fg.monitor;
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    let big = is_big(&m);
    // Jeu au-delà de 1080p : sa fenêtre, réduite en 1080p par la carte. Filmer l'écran 4K prend plus de la moitié
    // du GPU au jeu. Windows 10 entoure de jaune ce qui est capturé : on capture donc une copie hors de l'écran.
    let game_window = big && !window && pid.is_some();
    let sw = (1080 * mw / mh) & !1;
    let mut mirror = if game_window && !win::window_capture_borderless() { win::Mirror::new(fg.hwnd, sw, 1080, false) } else { None };
    let small = game_window
        .then(|| format!("gfxcapture=hwnd={}:max_framerate={}:width={sw}:height=1080:resize_mode=scale_aspect", mirror.as_ref().map_or(fg.hwnd, |m| m.hwnd) as usize, cfg.fps))
        .filter(|s| try_ffmpeg(cfg, s, &["-c:v".into(), "wrapped_avframe".into()]).is_ok());
    let big = big && small.is_none();
    // Fenêtre choisie sous Windows 10 : même copie, à la taille de son contenu au départ. Elle la suit partout, même cachée.
    let mut copy = None;
    if let Some(r) = win::content_bounds(fg.hwnd).filter(|_| window && !win::window_capture_borderless()) {
        let (w, h) = ((r.right - r.left) & !1, (r.bottom - r.top) & !1);
        mirror = win::Mirror::new(fg.hwnd, w, h, true);
        copy = mirror
            .as_ref()
            .map(|m| format!("gfxcapture=hwnd={}:max_framerate={}:width={w}:height={h}", m.hwnd as usize, cfg.fps))
            .filter(|s| try_ffmpeg(cfg, s, &["-c:v".into(), "wrapped_avframe".into()]).inspect_err(|e| { log(&format!("copie de fenêtre refusée : {e}")); }).is_ok());
        if copy.is_none() {
            mirror = None;
        }
    }
    let (src, key) = if let Some(s) = small {
        (s, "game".to_string())
    } else if let Some(s) = copy {
        (s, "window".to_string())
    } else if window && win::window_capture_borderless() {
        (format!("gfxcapture=hwnd={}:max_framerate={}:width=-2:height=-2", fg.hwnd as usize, cfg.fps), "window".to_string())
    } else if let Some((x, y, w, h)) = area {
        // La copie a échoué : l'écran recadré sur la fenêtre.
        // shortcut: ce qui passe devant est filmé et un déplacement n'est pas suivi, à revoir si la copie échoue vraiment quelque part.
        (format!("{screen}:offset_x={x}:offset_y={y}:video_size={w}x{h}"), screen.clone())
    } else {
        (screen.clone(), screen)
    };
    if src.starts_with("ddagrab") {
        check_screen(cfg, &src)?;
    }
    let video = video_args(cfg, &src, &key, big);
    let (ext, fmt) = container(&video);
    let file = format!("{game} {}.{ext}", win::local_stamp());
    let path = dir.join(&file);
    let ring = ring_dir(&path);
    let _ = std::fs::remove_dir_all(&ring);
    std::fs::create_dir_all(&ring)?;

    // Le tampon couvre au moins 2 min : clips "dernières secondes" et la plupart des clips début/fin.
    let cover = (cfg.clip_before + cfg.clip_after).max(120.0) + 4.0 * SEGMENT;
    let wrap = (cover / SEGMENT).ceil() as u32;
    let rn = ring_name(&path);
    let tee = format!(
        "[f={fmt}]{file}|[f=segment:onfail=ignore:segment_time={SEGMENT}:segment_wrap={wrap}:segment_list=.clippy/{rn}/ring.csv:\
         segment_list_type=csv:segment_list_size={wrap}:reset_timestamps=1:segment_format={fmt}].clippy/{rn}/r%03d.{ext}"
    );
    // Chaque piste aussi seule (copie, quelques Ko/s) : l'éditeur les lit sans relire toute la session.
    let tee: String = std::iter::once(tee)
        .chain((1..audio::SLOTS).map(|t| format!("[select=\\'a:{t}\\':f=webm:onfail=ignore].clippy/{file}.a{t}.webm")))
        .collect::<Vec<_>>()
        .join("|");
    let gop = (cfg.fps * 2).to_string();
    let mut cmd = Command::new(&cfg.ffmpeg);
    cmd.current_dir(&dir)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", &src])
        .args(["-f", "f32le", "-ar", &audio::RATE.to_string(), "-ac", &audio::CHANNELS.to_string(), "-i", "pipe:0"]);
    let split = (0..audio::SLOTS)
        .map(|t| format!("[s{t}]pan=stereo|c0=c{}|c1=c{}[a{t}]", t * 2, t * 2 + 1))
        .collect::<Vec<_>>()
        .join(";");
    let outs: String = (0..audio::SLOTS).map(|t| format!("[s{t}]")).collect();
    cmd.args(["-filter_complex", &format!("[1:a]asplit={}{outs};{split}", audio::SLOTS), "-map", "0:v"]);
    for t in 0..audio::SLOTS {
        let label = audio::TRACKS.get(t).map_or_else(|| format!("Appli {}", t - audio::TRACKS.len() + 1), |l| l.to_string());
        cmd.args(["-map", &format!("[a{t}]"), &format!("-metadata:s:a:{t}"), &format!("title={label}")]);
    }
    cmd.args(&video);
    // -shortest garde 10 s d'images brutes par défaut : 3,2 Go en 4K60. Le son n'a que 0,1 s de retard.
    cmd.args(["-shortest_buf_duration", "0.5"]);
    cmd.args(["-g", &gop, "-c:a", "libopus", "-b:a", "96k", "-b:a:0", "160k", "-flags", "+global_header", "-shortest", "-f", "tee", &tee]);
    let ffmpeg_log = std::fs::File::create(crate::config::data_dir().join("ffmpeg.log"))?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(ffmpeg_log)
        .creation_flags(NO_WINDOW | BELOW_NORMAL)
        .spawn()?;

    let t0 = Arc::new(OnceLock::new());
    let discord = win::root_process(&audio::DISCORD);
    let mic_missing = !matches!(cfg.mic.as_str(), "" | "default") && !audio::list_mics().contains(&cfg.mic);
    if mic_missing {
        log(&format!("micro « {} » absent : micro par défaut", cfg.mic));
    }
    let game_pid = Some(fg.pid).filter(|&p| p != 0 && Some(p) != discord);
    let audio = Audio::start(child.stdin.take().unwrap(), game_pid, &cfg.mic, t0.clone());
    let rec = Rec {
        child,
        tracks: audio.labels.clone(),
        audio: Some(audio),
        path,
        t0,
        spawned: Instant::now(),
        since: unix_now(),
        markers: vec![],
        events: vec![],
        ranges: Arc::default(),
        open_clip: None,
        ended: Arc::default(),
        pid,
        game,
        fg: fg.clone(),
        moved_to: None,
        mirror,
        by_window: src.starts_with("gfxcapture"),
        mic_missing,
    };
    rec.save_meta(false, None);
    if fg.pid != 0 {
        crate::covers::keep_icon(cfg, &rec.game, fg.pid);
    }
    log(&format!("début de {}", rec.path.display()));
    Ok(rec)
}

/// Lignes "r003.webm,début,fin" du tampon circulaire (temps de la session).
fn ring_segments(ring: &Path) -> Vec<(PathBuf, f64, f64)> {
    let text = std::fs::read_to_string(ring.join("ring.csv")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut it = l.rsplitn(3, ',');
            let (e, s, f) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?);
            Some((ring.join(f.trim_matches('"')), s, e))
        })
        .collect()
}

/// Découpe un clip dans le tampon circulaire dès que sa fin est écrite. Sinon il sera coupé en fin de session.
/// Rend le clip et son nombre de kills (0 = demandé à la main).
fn cut(cfg: &Config, session: &Path, game: &str, ranges: &Mutex<Vec<Range>>, tracks: &Mutex<Vec<String>>, idx: usize, ended: &AtomicBool) -> Option<(PathBuf, u32)> {
    let ring = ring_dir(session);
    let mut out = None;
    while !ended.load(Ordering::Relaxed) {
        let segs = ring_segments(&ring);
        // Relu à chaque tour : un clip automatique s'allonge à chaque kill (`add_kill`).
        let (start, end, kills) = {
            let r = &ranges.lock().unwrap()[idx];
            (r.start, r.end, r.kills)
        };
        let hold = if kills > 0 { KILL_BEFORE } else { 0.0 };
        if segs.iter().any(|s| s.2 >= end + hold) {
            let used: Vec<_> = segs.iter().filter(|s| s.2 > start && s.1 < end).collect();
            // Le tampon doit couvrir tout le début du clip (sinon il a déjà été écrasé).
            if used.first().is_some_and(|s| s.1 <= start + 0.5) {
                let parts: Vec<_> = used.iter().map(|(f, s, e)| (f.clone(), (start - s).max(0.0), end.min(*e) - s)).collect();
                out = media::export(cfg, &parts, None, "copy", &clip_name(game, kills), None, game, &|_| true).ok();
                // Les morceaux du tampon n'ont pas de fiche : sans les noms, l'éditeur ne verrait qu'une piste.
                if let Some(p) = &out {
                    media::edit_meta(p, |m| m.tracks = tracks.lock().unwrap().clone());
                }
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let r = &mut ranges.lock().unwrap()[idx];
    r.state = if out.is_some() { State::Done } else { State::Pending };
    out.map(|p| (p, r.kills))
}

#[allow(clippy::too_many_arguments)]
fn instant_clip(app: &AppHandle, cfg: &Config, session: &Path, game: &str, ranges: &Mutex<Vec<Range>>, tracks: &Mutex<Vec<String>>, idx: usize, ended: &AtomicBool, mon: windows::Win32::Foundation::RECT) {
    if let Some((p, kills)) = cut(cfg, session, game, ranges, tracks, idx, ended) {
        let _ = app.emit("media-changed", ());
        if cfg.overlay && kills > 0 {
            // Pas « Clip prêt » : ses boutons prendraient les clics du jeu.
            crate::overlay::show(app, mon, "clip", "Clip automatique", &if kills == 1 { "1 kill".into() } else { format!("{kills} kills") });
        } else if cfg.overlay {
            crate::overlay::clip_ready(app, mon, &p);
        }
    }
}

/// Arrête ffmpeg proprement, répare si besoin, coupe les clips restants, vignette, quota.
pub fn finish(app: &AppHandle, sh: &Shared, mut rec: Rec) {
    let levels = rec.audio.take().map(|a| {
        let l = a.levels.clone();
        // Ferme stdin : avec -shortest, ffmpeg finalise le fichier. À part : si ffmpeg est en retard et ne lit plus
        // le son, l'arrêt attendrait sans fin et le délai ci-dessous ne jouerait jamais.
        std::thread::spawn(move || a.stop());
        l
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let clean = loop {
        match rec.child.try_wait() {
            Ok(Some(s)) => break s.success(),
            _ if Instant::now() > deadline => {
                let _ = rec.child.kill();
                break false;
            }
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    rec.mirror = None;
    rec.ended.store(true, Ordering::Relaxed);
    let _ = app.emit("status", sh.status());
    let cfg = sh.cfg();
    if !rec.path.exists() {
        return;
    }
    // ffmpeg tué ou planté : la vidéo est lisible (Matroska) mais sans index, on le reconstruit.
    let whole = clean || media::repair(&cfg, &rec.path);
    let real = media::probe_duration(&cfg, &rec.path);
    let duration = real.unwrap_or_else(|| rec.now());
    if let Some(s) = rec.open_clip.take() {
        rec.ranges.lock().unwrap().push(Range { start: s, end: duration, state: State::Pending, kills: 0 });
    }
    rec.save_meta(true, real);
    if !whole {
        media::edit_meta(&rec.path, |m| m.complete = false); // réparation refaite au prochain démarrage
    }
    if let Some(l) = levels {
        media::save_levels(&rec.path, std::mem::take(&mut *l.lock().unwrap()));
    }
    let _ = app.emit("media-changed", ());
    media::make_thumb(&cfg, &rec.path, duration);
    // Attend les clips instantanés en cours, puis coupe ceux qui n'ont pas pu l'être depuis la session.
    let wait = Instant::now() + Duration::from_secs(60);
    while rec.ranges.lock().unwrap().iter().any(|r| r.state == State::Busy) && Instant::now() < wait {
        std::thread::sleep(Duration::from_millis(200));
    }
    let pending: Vec<(f64, f64, u32)> = rec.ranges.lock().unwrap().iter().filter(|r| r.state == State::Pending).map(|r| (r.start, r.end.min(duration), r.kills)).collect();
    for (s, e, kills) in pending {
        if let Err(err) = media::export(&cfg, &[(rec.path.clone(), s, e)], None, "copy", &clip_name(&rec.game, kills), None, &rec.game, &|_| true) {
            log(&format!("clip de {} raté : {err}", hms(s)));
            media::clip_failed(&rec.path, s, (e - cfg.clip_after).max(s));
        }
    }
    let _ = std::fs::remove_dir_all(ring_dir(&rec.path));
    // La partie suivante a pu démarrer entre-temps.
    media::cleanup(&cfg, &sh.recording_path().into_iter().chain([rec.path.clone()]).collect::<Vec<_>>());
    let _ = app.emit("media-changed", ());
    if cfg.game_events && crate::gta::EXES.iter().any(|e| rec.fg.exe.eq_ignore_ascii_case(e)) {
        // shortcut: Clippy quitté pendant la recherche, ces morts manquent ; la refaire au démarrage si ça arrive.
        let found = crate::gta::deaths(&cfg, &rec.path);
        if !found.is_empty() && rec.path.exists() {
            media::edit_meta(&rec.path, |m| m.events = found.into_iter().map(|t| (t, media::Event::Death)).collect());
            let _ = app.emit("media-changed", ());
        }
    }
}

/// Autotest (build debug, `--selftest`) : enregistrement manuel, repère, clip instantané, arrêt, puis quitte.
#[cfg(debug_assertions)]
pub fn selftest(app: AppHandle, sh: Arc<Shared>) {
    std::thread::spawn(move || {
        let step = |s| std::thread::sleep(Duration::from_secs(s));
        step(1);
        eprintln!("selftest: start {:?}", toggle(&app, &sh).map(|s| s.game));
        step(8);
        on_hotkey(&app, &sh, win::HOTKEY_MARKER);
        step(4);
        on_hotkey(&app, &sh, win::HOTKEY_CLIP);
        step(12);
        eprintln!("selftest: instant clips {:?}", std::fs::read_dir(sh.cfg().clips_dir()).map(|d| d.count()));
        let _ = toggle(&app, &sh);
        while sh.rec.lock().unwrap().is_some() {
            step(1);
        }
        step(15);
        eprintln!("selftest: done");
        app.exit(0);
    });
}

/// Autotest changement d'écran (build debug) : suit la fenêtre CLIPPY_TEST_HWND comme un jeu pendant 20 s.
#[cfg(debug_assertions)]
pub fn selftest_follow(app: AppHandle, sh: Arc<Shared>, hwnd: isize) {
    std::thread::spawn(move || {
        let monitor = win::window_monitor(hwnd).expect("fenêtre de test");
        let mut pid = 0;
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(windows::Win32::Foundation::HWND(hwnd as *mut _), Some(&mut pid));
        }
        let fg = win::Foreground { hwnd, pid, exe: "test.exe".into(), monitor, fullscreen: true };
        let rec = start(&sh.cfg(), &fg, Some(pid), false).unwrap();
        rec.overlay(&app, &sh.cfg(), true);
        *sh.rec.lock().unwrap() = Some(rec);
        std::thread::sleep(Duration::from_secs(20));
        let _ = toggle(&app, &sh);
        std::thread::sleep(Duration::from_secs(10));
        eprintln!("selftest: done");
        app.exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nom accepté par ffmpeg, qui refusait l'apostrophe et le %.
    #[test]
    fn game_names() {
        assert_eq!(game_name("Baldur's Gate.exe"), "Baldur’s Gate");
        assert_eq!(game_name("[100%].exe"), "100");
        assert_eq!(game_name("%.exe"), "Jeu");
        assert_eq!(game_name("RobloxPlayerBeta.exe"), "Roblox");
        assert_eq!(game_name("Godot_v4.8-stable_win64.exe"), "Godot");
    }

    #[test]
    fn kills_in_a_row() {
        let mut r = vec![];
        assert_eq!(add_kill(&mut r, 100.0, 101.0), Some(0));
        r.push(Range { start: 90.0, end: 120.0, state: State::Busy, kills: 0 }); // clip demandé à la main entre-temps
        assert_eq!(add_kill(&mut r, 120.0, 122.0), None, "le clip d'après commencerait avant la fin du premier");
        assert_eq!((r[0].start, r[0].end, r[0].kills), (85.0, 130.0, 2));
        assert_eq!(add_kill(&mut r, 146.0, 146.0), Some(2), "déjà coupé");
        assert_eq!((r[2].start, r[0].end), (131.0, 130.0));
    }

    #[test]
    fn free_space() {
        assert!(win::free_space(&std::env::temp_dir()).unwrap() > 0);
        assert_eq!(win::free_space(Path::new("?:\\nulle part")), None, "illisible : on enregistre quand même");
    }

    /// Filme la copie d'une vraie fenêtre ouverte : `cargo test mirror -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn mirror() {
        let cfg = Config::load(); // le ffmpeg de Clippy, pas celui du PATH
        let src = win::windows().into_iter().find(|w| !w.minimized).expect("une fenêtre ouverte");
        let m = win::Mirror::new(src.hwnd, 1920, 1080, false).expect("copie");
        let grab = format!("gfxcapture=hwnd={}:max_framerate=60:width=1920:height=1080", m.hwnd as usize);
        try_ffmpeg(&cfg, &grab, &["-c:v".into(), "wrapped_avframe".into()]).unwrap();
        println!("copie de {} filmée", src.exe);
    }

    /// Deux kills pendant un vrai enregistrement de l'écran : un seul clip, coupé en pleine partie (~40 s, sans fenêtre ni son).
    /// `cargo test auto_clip -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn auto_clip() {
        let dir = std::env::temp_dir().join(format!("clippy-kills-{}", std::process::id()));
        let cfg = Config { videos_dir: dir.to_string_lossy().into(), ..Config::load() };
        std::fs::create_dir_all(cfg.sessions_dir().join(".clippy")).unwrap();
        let s = win::screens().remove(0);
        let mut rec = start(&cfg, &win::Foreground { hwnd: 0, pid: 0, exe: "essai.exe".into(), monitor: s.rect, fullscreen: true }, None, false).unwrap();
        let wait = |t| while rec.now() < t { std::thread::sleep(Duration::from_millis(50)) };
        wait(3.0);
        assert_eq!(add_kill(&mut rec.ranges.lock().unwrap(), 3.0, rec.now()), Some(0));
        let out = std::thread::scope(|sc| {
            let job = sc.spawn(|| cut(&cfg, &rec.path, &rec.game, &rec.ranges, &rec.tracks, 0, &rec.ended));
            wait(8.0);
            assert_eq!(add_kill(&mut rec.ranges.lock().unwrap(), 8.0, rec.now()), None);
            job.join().unwrap()
        });
        let at = rec.now();
        let audio = rec.audio.take().unwrap();
        std::thread::spawn(move || audio.stop());
        let t = Instant::now();
        while rec.child.try_wait().unwrap().is_none() && t.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = rec.child.kill();
        let (clip, kills) = out.expect("clip coupé pendant la partie");
        let len = media::probe_duration(&cfg, &clip).unwrap();
        assert_eq!(media::read_meta(&clip).tracks.len(), audio::SLOTS, "noms des pistes");
        println!("{} : {len:.1} s, prêt à {at:.1} s", clip.file_name().unwrap().to_string_lossy());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(kills == 2 && (17.0..21.0).contains(&len), "de 0 à 18 s");
    }

    /// Enregistre une fenêtre verte immobile qu'on déplace, cache, agrandit et réduit : le milieu de l'image doit rester vert,
    /// et le haut aussi au départ (pas de barre de titre).
    /// `cargo test follow_window -- --ignored --nocapture` (ouvre deux petites fenêtres ~12 s).
    #[test]
    #[ignore]
    fn follow_window() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOZORDER, SW_MINIMIZE, SW_SHOWNOACTIVATE};
        let form = |title: &str, color: &str| {
            let ps = format!("Add-Type -A System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text='{title}'; $f.BackColor='{color}'; $f.StartPosition='Manual'; $f.Left=100; $f.Top=100; $f.Width=800; $f.Height=500; $f.ShowDialog()");
            let child = Command::new("powershell").args(["-NoProfile", "-Command", &ps]).creation_flags(NO_WINDOW).spawn().unwrap();
            let t = Instant::now();
            loop {
                if let Some(w) = win::windows().into_iter().find(|w| w.title == title) {
                    break (child, w.hwnd);
                }
                assert!(t.elapsed() < Duration::from_secs(10), "fenêtre de test absente");
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let (mut a, green) = form("clippy-vert", "Lime");
        let (mut b, red) = form("clippy-rouge", "Red");
        let dir = std::env::temp_dir().join("clippy-follow");
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = Config::load(); // le ffmpeg de Clippy, pas celui du PATH
        cfg.videos_dir = dir.to_string_lossy().into_owned();
        std::fs::create_dir_all(cfg.sessions_dir().join(".clippy")).unwrap();
        let fg = win::describe(HWND(green as *mut _)).unwrap();
        // Comme la détection d'un jeu en fenêtre : `start` doit choisir la fenêtre tout seul.
        let mut rec = start(&cfg, &fg, Some(fg.pid), false).unwrap();
        let copied = rec.mirror.is_some();
        let pos = |h: isize, x, y, w, hh| unsafe { SetWindowPos(HWND(h as *mut _), None, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        wait(2000);
        for i in 0..40 {
            pos(green, 100 + i * 20, 100 + i * 8, 800, 500);
            wait(25);
        }
        unsafe { SetWindowPos(HWND(red as *mut _), Some(HWND_TOPMOST), 900, 420, 800, 500, SWP_NOACTIVATE).unwrap() };
        wait(1000);
        pos(green, -400, 200, 800, 500);
        wait(1000);
        let far = win::screens().into_iter().map(|s| s.rect).max_by_key(|r| r.right).unwrap();
        pos(green, far.left + 50, far.top + 50, 500, 700);
        wait(1500);
        unsafe {
            let _ = ShowWindow(HWND(green as *mut _), SW_MINIMIZE);
            wait(1500);
            let _ = ShowWindow(HWND(green as *mut _), SW_SHOWNOACTIVATE);
        }
        wait(1000);
        let audio = rec.audio.take().unwrap();
        std::thread::spawn(move || audio.stop());
        let t = Instant::now();
        while rec.child.try_wait().unwrap().is_none() && t.elapsed() < Duration::from_secs(8) {
            wait(50);
        }
        let clean = matches!(rec.child.try_wait(), Ok(Some(s)) if s.success());
        let _ = (rec.child.kill(), a.kill(), b.kill());
        let raw = Command::new(&cfg.ffmpeg).args(["-v", "error", "-i"]).arg(&rec.path).args(["-vf", "fps=4,crop=2:2:iw/2:ih/2,format=rgb24", "-f", "rawvideo", "-"]).output().unwrap().stdout;
        let px: Vec<_> = raw.chunks(12).map(|p| (p[0], p[1], p[2])).collect();
        println!("{} ({} images à 4/s) copie={copied} : {px:?}", rec.path.display(), px.len());
        let first = Command::new(&cfg.ffmpeg).args(["-v", "error", "-ss", "1", "-i"]).arg(&rec.path).args(["-frames:v", "1", "-vf", "format=rgb24", "-f", "rawvideo", "-"]).output().unwrap().stdout;
        let bar = first.chunks(3).take(784 * 30).filter(|p| !(p[1] > 200 && p[0] < 60 && p[2] < 60)).count();
        println!("pixels de barre de titre : {bar}");
        assert!(!first.is_empty() && bar == 0, "barre de titre filmée");
        assert!(clean, "ffmpeg ne s'est pas arrêté proprement");
        assert!(copied && px.len() >= 32, "vidéo trop courte ou sans copie");
        assert!(px.iter().skip(1).all(|p| p.1 > 200 && p.0 < 60 && p.2 < 60), "la fenêtre a été perdue");
    }

    /// Pause de l'éditeur : `cargo test covered -- --ignored` (ouvre deux petites fenêtres quelques secondes).
    #[test]
    #[ignore]
    fn covered() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, ShowWindow, SWP_NOZORDER, SW_MINIMIZE};
        let form = |title: &str| {
            let ps = format!("Add-Type -A System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text='{title}'; $f.StartPosition='Manual'; $f.Left=100; $f.Top=100; $f.Width=600; $f.Height=400; $f.ShowDialog()");
            let child = Command::new("powershell").args(["-NoProfile", "-Command", &ps]).creation_flags(NO_WINDOW).spawn().unwrap();
            let t = Instant::now();
            loop {
                if let Some(w) = win::windows().into_iter().find(|w| w.title == title) {
                    break (child, w.hwnd);
                }
                assert!(t.elapsed() < Duration::from_secs(10), "fenêtre de test absente");
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let (mut a, player) = form("clippy-lecteur");
        let (mut b, other) = form("clippy-autre");
        let mut seen = vec![];
        for x in [100, 720] {
            unsafe { SetWindowPos(HWND(other as *mut _), None, x, 100, 600, 400, SWP_NOZORDER).unwrap() };
            win::bring_front(other);
            seen.push(win::covered(player));
        }
        unsafe {
            let _ = ShowWindow(HWND(player as *mut _), SW_MINIMIZE);
        }
        seen.push(win::covered(player));
        let _ = (a.kill(), b.kill());
        assert_eq!(seen, [true, false, true], "devant, à côté, réduite");
    }

    /// Le choix des Réglages passe en premier et les autres restent en secours ; « auto » garde l'ordre habituel.
    #[test]
    fn encoder_choice_first() {
        let list = |e: &str| encoder_candidates(&Config { encoder: e.into(), ..Default::default() }, false);
        let auto = list("auto");
        assert!(auto[0].contains(&"av1_nvenc".into()));
        for e in crate::config::ENCODERS {
            let l = list(e);
            assert!(l[0].contains(&e.to_string()) && l.len() == auto.len(), "{e}");
        }
    }

    /// Chaque choix proposé sur ce PC, essayé sur l'écran : `cargo test encoder_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn encoder_real() {
        let mut cfg = Config::load();
        let t = Instant::now();
        let works = media::encoders(&cfg);
        println!("{works:?} en {:?}", t.elapsed());
        let src = "ddagrab=output_idx=0:framerate=60";
        for e in works {
            cfg.encoder = e.into();
            let v = video_args(&cfg, src, src, false);
            println!("{e} -> {} ({})", v[v.iter().position(|a| a == "-c:v").unwrap() + 1], container(&v).0);
        }
    }

    /// Dépend de l'écran branché : `cargo test screen_probe -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn screen_probe() {
        let cfg = Config::load(); // le ffmpeg de Clippy, pas celui du PATH
        for s in win::screens() {
            let t = Instant::now();
            let r = check_screen(&cfg, &format!("ddagrab=output_idx={}:framerate=60", s.idx));
            println!("écran {} {}x{} : {r:?} en {:?}", s.idx + 1, s.w, s.h, t.elapsed());
            assert!(r.is_ok() || r.unwrap_err().to_string() == HDR);
        }
    }
}
