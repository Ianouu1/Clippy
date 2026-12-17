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
    ranges: Arc<Mutex<Vec<Range>>>,
    open_clip: Option<f64>,
    ended: Arc<AtomicBool>,
    /// None = enregistrement manuel (arrêté seulement à la main).
    pid: Option<u32>,
    game: String,
    /// Fenêtre suivie et écran capturé ; `moved_to` = nouvel écran vu une fois (on attend confirmation).
    fg: win::Foreground,
    moved_to: Option<windows::Win32::Foundation::RECT>,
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
            crate::overlay::show(app, self.fg.monitor, "rec", "Enregistrement", &self.game);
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

    fn save_meta(&self, complete: bool, duration: f64) {
        let tracks = self.tracks.lock().unwrap().clone();
        // Clips instantanés : leurs passages comptent comme clippés (ceux encore en attente sont coupés en fin de session).
        let clipped = self.ranges.lock().unwrap().iter().map(|r| (r.start, r.end)).collect();
        media::write_meta(&self.path, &media::Meta { duration, markers: self.markers.clone(), game: self.game.clone(), tracks, complete, favorite: false, clipped, auto: None });
    }
}

pub struct Shared {
    pub cfg: Mutex<Config>,
    pub rec: Mutex<Option<Rec>>,
    /// Jeu arrêté à la main : on ne le relance pas automatiquement, mais « Reprendre » le relance.
    ignored: Mutex<Option<win::Foreground>>,
    /// Dernier jeu / dernière fenêtre vus au premier plan : cible du bouton Enregistrer cliqué depuis Clippy.
    last: Mutex<(Option<win::Foreground>, Option<win::Foreground>)>,
    pub hotkey_thread: AtomicU32,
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
        Arc::new(Shared { cfg: Mutex::new(cfg), rec: Mutex::new(None), ignored: Mutex::new(None), last: Mutex::new((None, None)), hotkey_thread: AtomicU32::new(0) })
    }

    pub fn cfg(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }

    pub fn status(&self) -> Status {
        match &*self.rec.lock().unwrap() {
            Some(r) => Status { recording: true, game: Some(r.game.clone()), since: Some(r.since), manual: r.pid.is_none(), paused: None },
            None => {
                let paused = self.ignored.lock().unwrap().as_ref().filter(|f| f.pid != std::process::id()).map(|f| game_name(&f.exe));
                Status { recording: false, game: None, since: None, manual: false, paused }
            }
        }
    }

    pub fn recording_path(&self) -> Option<PathBuf> {
        self.rec.lock().unwrap().as_ref().map(|r| r.path.clone())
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
                [c.marker_hotkey, c.clip_hotkey, c.record_hotkey, c.clip_end_hotkey]
            };
            win::hotkey_loop(keys, |id| on_hotkey(&app, &sh, id), &sh.hotkey_thread);
        });
    }
    {
        let (sh, app) = (sh.clone(), app.clone());
        std::thread::spawn(move || {
            let cfg = sh.cfg();
            if media::repair_all(&cfg) + media::cleanup(&cfg, sh.recording_path().as_deref()) > 0 {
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

fn tick(app: &AppHandle, sh: &Arc<Shared>, candidate: &mut Option<u32>) {
    let cfg = sh.cfg();
    let mut guard = sh.rec.lock().unwrap();
    if let Some(rec) = guard.as_mut() {
        // ffmpeg mort (changement de mode d'affichage, pilote…) : on clôt, la boucle relance une nouvelle partie.
        let died = matches!(rec.child.try_wait(), Ok(Some(_)));
        let game_gone = rec.pid.is_some_and(|p| !win::process_alive(p));
        if died || game_gone {
            let rec = guard.take().unwrap();
            drop(guard);
            rec.overlay(app, &cfg, false);
            let _ = app.emit("status", sh.status());
            finish(app, sh, rec);
            return;
        }
        // Le jeu a changé d'écran (ex. écran -> télé) : nouvelle capture sur le bon écran, deux fois de suite pour ignorer un glissé.
        let now_on = rec.pid.and_then(|_| win::window_monitor(rec.fg.hwnd)).filter(|m| *m != rec.fg.monitor);
        if now_on.is_some() && now_on == rec.moved_to {
            let mut fg = rec.fg.clone();
            fg.monitor = now_on.unwrap();
            match start(&cfg, &fg, rec.pid) {
                Ok(new) => {
                    let old = std::mem::replace(rec, new);
                    drop(guard);
                    let _ = app.emit("media-changed", ());
                    let (app, sh) = (app.clone(), sh.clone());
                    std::thread::spawn(move || finish(&app, &sh, old));
                }
                Err(e) => eprintln!("changement d'écran : {e}"),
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
            match start(&cfg, &f, Some(f.pid)) {
                Ok(rec) => {
                    rec.overlay(app, &cfg, true);
                    *guard = Some(rec);
                    drop(guard);
                    if cfg.sounds {
                        win::beep(true);
                    }
                    let _ = app.emit("status", sh.status());
                    let _ = app.emit("media-changed", ());
                }
                Err(e) => eprintln!("démarrage impossible : {e}"),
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

fn on_hotkey(app: &AppHandle, sh: &Arc<Shared>, id: i32) {
    let cfg = sh.cfg();
    if id == win::HOTKEY_RECORD {
        let _ = toggle(app, sh);
        return;
    }
    let mut guard = sh.rec.lock().unwrap();
    let Some(rec) = guard.as_mut() else {
        if cfg.sounds {
            win::beep(false);
        }
        return;
    };
    let t = rec.now();
    let startstop = cfg.clip_mode == "startstop";
    if id == win::HOTKEY_CLIP_END && (!startstop || rec.open_clip.is_none()) {
        if cfg.sounds {
            win::beep(false);
        }
        return;
    }
    let range = if id == win::HOTKEY_MARKER {
        rec.markers.push(t);
        rec.save_meta(false, 0.0);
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
        ranges.push(Range { start, end, state: State::Busy });
        let idx = ranges.len() - 1;
        drop(ranges);
        let (app, cfg, path, game) = (app.clone(), cfg.clone(), rec.path.clone(), rec.game.clone());
        let (ranges, ended) = (rec.ranges.clone(), rec.ended.clone());
        std::thread::spawn(move || instant_clip(&app, &cfg, &path, &game, &ranges, idx, &ended));
    }
    if cfg.sounds {
        win::beep(true);
    }
}

fn hms(t: f64) -> String {
    let d = t as u64;
    if d >= 3600 { format!("{}:{:02}:{:02}", d / 3600, d / 60 % 60, d % 60) } else { format!("{}:{:02}", d / 60, d % 60) }
}

pub fn toggle(app: &AppHandle, sh: &Arc<Shared>) -> Result<Status, String> {
    let current = sh.rec.lock().unwrap().take();
    let mut res = Ok(());
    match current {
        Some(rec) => {
            // Arrêt à la main : on ne relance pas automatiquement ce jeu tant qu'il tourne.
            *sh.ignored.lock().unwrap() = if rec.pid.is_some() { Some(rec.fg.clone()) } else { win::foreground() };
            rec.overlay(app, &sh.cfg(), false);
            let (app, sh) = (app.clone(), sh.clone());
            std::thread::spawn(move || finish(&app, &sh, rec));
        }
        None => {
            let cfg = sh.cfg();
            let alive = |f: &win::Foreground| win::process_alive(f.pid);
            let paused = sh.ignored.lock().unwrap().take().filter(|f| f.pid != std::process::id() && alive(f));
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
                    start(&cfg, &f, pid)
                        .map(|rec| {
                            rec.overlay(app, &cfg, true);
                            *sh.rec.lock().unwrap() = Some(rec);
                        })
                        .map_err(|e| format!("Démarrage impossible : {e}"))
                }
                None => Err("Aucun jeu trouvé : lance ton jeu, puis réessaie (ou utilise le raccourci en jeu).".into()),
            };
        }
    }
    if sh.cfg().sounds {
        win::beep(res.is_ok());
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

fn game_name(exe: &str) -> String {
    match media::clean_name(exe.trim_end_matches(".exe").trim_end_matches(".EXE")).replace(['[', ']'], "") {
        g if g.is_empty() => "Jeu".to_string(),
        g => g,
    }
}

fn start(cfg: &Config, fg: &win::Foreground, pid: Option<u32>) -> std::io::Result<Rec> {
    let game = game_name(&fg.exe);
    let dir = cfg.sessions_dir();
    let file = format!("{game} {}.webm", win::local_stamp());
    let path = dir.join(&file);
    let ring = ring_dir(&path);
    let _ = std::fs::remove_dir_all(&ring);
    std::fs::create_dir_all(&ring)?;
    let idx = win::output_index(fg.monitor);

    // Le tampon couvre au moins 2 min : clips "dernières secondes" et la plupart des clips début/fin.
    let cover = (cfg.clip_before + cfg.clip_after).max(120.0) + 4.0 * SEGMENT;
    let wrap = (cover / SEGMENT).ceil() as u32;
    let rn = ring_name(&path);
    let tee = format!(
        "[f=webm]{file}|[f=segment:onfail=ignore:segment_time={SEGMENT}:segment_wrap={wrap}:segment_list=.clippy/{rn}/ring.csv:\
         segment_list_type=csv:segment_list_size={wrap}:reset_timestamps=1:segment_format=webm].clippy/{rn}/r%03d.webm"
    );
    let gop = (cfg.fps * 2).to_string();
    let mut cmd = Command::new(&cfg.ffmpeg);
    cmd.current_dir(&dir)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("ddagrab=output_idx={idx}:framerate={}", cfg.fps))
        .args(["-thread_queue_size", "1024", "-f", "f32le", "-ar", &audio::RATE.to_string(), "-ac", &audio::CHANNELS.to_string(), "-i", "pipe:0"]);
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
    cmd.args(["-c:v", &cfg.encoder]);
    if cfg.encoder.contains("nvenc") {
        // Qualité constante, plafonnée pour les scènes très chargées. Mesuré sur GTA : CQ 34 ≈ 10 Mb/s, VMAF 88.
        cmd.args(["-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq", &cfg.quality.to_string(), "-b:v", "0", "-maxrate", "20M", "-bufsize", "40M"]);
    } else {
        // shortcut: réglages qualité seulement pour NVENC, à étendre si un jour GPU AMD/Intel.
        cmd.args(["-b:v", "0"]);
    }
    cmd.args(["-g", &gop, "-c:a", "libopus", "-b:a", "96k", "-b:a:0", "160k", "-flags", "+global_header", "-shortest", "-f", "tee", &tee]);
    let log = std::fs::File::create(crate::config::data_dir().join("ffmpeg.log"))?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log)
        .creation_flags(NO_WINDOW | BELOW_NORMAL)
        .spawn()?;

    let t0 = Arc::new(OnceLock::new());
    let discord = win::root_process(&["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe"]);
    // shortcut: Discord lancé après le début de la partie n'est pas capturé sur sa piste (il reste dans "Tout").
    let game_pid = Some(fg.pid).filter(|&p| Some(p) != discord);
    let audio = Audio::start(child.stdin.take().unwrap(), game_pid, discord, &cfg.mic, t0.clone());
    let rec = Rec {
        child,
        tracks: audio.labels.clone(),
        audio: Some(audio),
        path,
        t0,
        spawned: Instant::now(),
        since: unix_now(),
        markers: vec![],
        ranges: Arc::default(),
        open_clip: None,
        ended: Arc::default(),
        pid,
        game,
        fg: fg.clone(),
        moved_to: None,
    };
    rec.save_meta(false, 0.0);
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
fn instant_clip(app: &AppHandle, cfg: &Config, session: &Path, game: &str, ranges: &Mutex<Vec<Range>>, idx: usize, ended: &AtomicBool) {
    let (start, end) = {
        let r = &ranges.lock().unwrap()[idx];
        (r.start, r.end)
    };
    let ring = ring_dir(session);
    let mut ok = false;
    while !ended.load(Ordering::Relaxed) {
        let segs = ring_segments(&ring);
        if segs.iter().any(|s| s.2 >= end) {
            let used: Vec<_> = segs.iter().filter(|s| s.2 > start && s.1 < end).collect();
            // Le tampon doit couvrir tout le début du clip (sinon il a déjà été écrasé).
            if used.first().is_some_and(|s| s.1 <= start + 0.5) {
                let parts: Vec<_> = used.iter().map(|(f, s, e)| (f.clone(), (start - s).max(0.0), end.min(*e) - s)).collect();
                let name = format!("{game} clip {}", win::local_stamp());
                ok = media::export(cfg, &parts, None, "copy", &name, None, game).is_ok();
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    ranges.lock().unwrap()[idx].state = if ok { State::Done } else { State::Pending };
    if ok {
        let _ = app.emit("media-changed", ());
    }
}

/// Arrête ffmpeg proprement, répare si besoin, coupe les clips restants, vignette, quota.
pub fn finish(app: &AppHandle, sh: &Shared, mut rec: Rec) {
    if let Some(a) = rec.audio.take() {
        a.stop(); // ferme stdin : avec -shortest, ffmpeg finalise le fichier
    }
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
    rec.ended.store(true, Ordering::Relaxed);
    let _ = app.emit("status", sh.status());
    let cfg = sh.cfg();
    if !rec.path.exists() {
        return;
    }
    if !clean {
        // ffmpeg tué ou planté : la vidéo est lisible (Matroska) mais sans index, on le reconstruit.
        media::repair(&cfg, &rec.path);
    }
    let duration = media::probe_duration(&cfg, &rec.path).unwrap_or_else(|| rec.now());
    if let Some(s) = rec.open_clip.take() {
        rec.ranges.lock().unwrap().push(Range { start: s, end: duration, state: State::Pending });
    }
    rec.save_meta(true, duration);
    let _ = app.emit("media-changed", ());
    media::make_thumb(&cfg, &rec.path, duration);
    // Attend les clips instantanés en cours, puis coupe ceux qui n'ont pas pu l'être depuis la session.
    let wait = Instant::now() + Duration::from_secs(60);
    while rec.ranges.lock().unwrap().iter().any(|r| r.state == State::Busy) && Instant::now() < wait {
        std::thread::sleep(Duration::from_millis(200));
    }
    let pending: Vec<(f64, f64)> = rec.ranges.lock().unwrap().iter().filter(|r| r.state == State::Pending).map(|r| (r.start, r.end.min(duration))).collect();
    for (s, e) in pending {
        let _ = media::export(&cfg, &[(rec.path.clone(), s, e)], None, "copy", &format!("{} clip {}", rec.game, win::local_stamp()), None, &rec.game);
    }
    let _ = std::fs::remove_dir_all(ring_dir(&rec.path));
    media::cleanup(&cfg, Some(&rec.path));
    let _ = app.emit("media-changed", ());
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
        let rec = start(&sh.cfg(), &fg, Some(pid)).unwrap();
        rec.overlay(&app, &sh.cfg(), true);
        *sh.rec.lock().unwrap() = Some(rec);
        std::thread::sleep(Duration::from_secs(20));
        let _ = toggle(&app, &sh);
        std::thread::sleep(Duration::from_secs(10));
        eprintln!("selftest: done");
        app.exit(0);
    });
}
