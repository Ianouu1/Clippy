//! Enregistrement : ffmpeg capture l'écran (DXGI, sur GPU) et encode en AV1 matériel ;
//! le son du PC (WASAPI loopback) lui arrive par stdin. Rien ne transite par la RAM en dehors de l'audio.
use crate::config::Config;
use crate::{media, win};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

pub const NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL: u32 = 0x0000_4000;

pub struct Rec {
    child: Child,
    stop: Arc<AtomicBool>,
    audio: Option<JoinHandle<()>>,
    pub path: PathBuf,
    started: Instant,
    since: u64,
    markers: Vec<f64>,
    /// None = enregistrement manuel (arrêté seulement à la main).
    pid: Option<u32>,
    game: String,
}

pub struct Shared {
    pub cfg: Mutex<Config>,
    pub rec: Mutex<Option<Rec>>,
    /// Jeu arrêté à la main : on ne le relance pas automatiquement.
    ignored_pid: Mutex<Option<u32>>,
    pub hotkey_thread: AtomicU32,
}

#[derive(Serialize, Clone)]
pub struct Status {
    recording: bool,
    game: Option<String>,
    since: Option<u64>,
    manual: bool,
}

impl Shared {
    pub fn new(cfg: Config) -> Arc<Shared> {
        Arc::new(Shared { cfg: Mutex::new(cfg), rec: Mutex::new(None), ignored_pid: Mutex::new(None), hotkey_thread: AtomicU32::new(0) })
    }

    pub fn cfg(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }

    pub fn status(&self) -> Status {
        match &*self.rec.lock().unwrap() {
            Some(r) => Status { recording: true, game: Some(r.game.clone()), since: Some(r.since), manual: r.pid.is_none() },
            None => Status { recording: false, game: None, since: None, manual: false },
        }
    }

    pub fn recording_path(&self) -> Option<PathBuf> {
        self.rec.lock().unwrap().as_ref().map(|r| r.path.clone())
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Boucle de détection : un coup d'œil toutes les 2 s, rien d'autre.
pub fn spawn(app: AppHandle, sh: Arc<Shared>) {
    {
        let (sh, app) = (sh.clone(), app.clone());
        std::thread::spawn(move || {
            let keys = || {
                let c = sh.cfg();
                (c.clip_hotkey, c.record_hotkey)
            };
            win::hotkey_loop(keys, |id| on_hotkey(&app, &sh, id), &sh.hotkey_thread);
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

fn tick(app: &AppHandle, sh: &Shared, candidate: &mut Option<u32>) {
    let cfg = sh.cfg();
    let mut guard = sh.rec.lock().unwrap();
    if let Some(rec) = guard.as_mut() {
        let died = matches!(rec.child.try_wait(), Ok(Some(_)));
        let game_gone = rec.pid.is_some_and(|p| !win::process_alive(p));
        if died || game_gone {
            let rec = guard.take().unwrap();
            drop(guard);
            finish(app, sh, rec);
        }
        return;
    }
    let fg = win::foreground();
    let ignored = *sh.ignored_pid.lock().unwrap();
    match fg.filter(|f| win::is_game(f, &cfg) && Some(f.pid) != ignored) {
        // Deux coups d'œil d'affilée sur le même jeu : évite de démarrer sur un plein écran furtif.
        Some(f) if *candidate == Some(f.pid) => {
            *candidate = None;
            match start(&cfg, &f, Some(f.pid)) {
                Ok(rec) => {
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
        *sh.ignored_pid.lock().unwrap() = None;
    }
}

fn on_hotkey(app: &AppHandle, sh: &Arc<Shared>, id: i32) {
    let sounds = sh.cfg().sounds;
    if id == win::HOTKEY_CLIP {
        let ok = match sh.rec.lock().unwrap().as_mut() {
            Some(r) => {
                r.markers.push(r.started.elapsed().as_secs_f64());
                true
            }
            None => false,
        };
        if sounds {
            win::beep(ok);
        }
    } else if id == win::HOTKEY_RECORD {
        toggle(app, sh);
    }
}

pub fn toggle(app: &AppHandle, sh: &Arc<Shared>) -> Status {
    let current = sh.rec.lock().unwrap().take();
    match current {
        Some(rec) => {
            *sh.ignored_pid.lock().unwrap() = rec.pid;
            let (app, sh) = (app.clone(), sh.clone());
            std::thread::spawn(move || finish(&app, &sh, rec));
        }
        None => {
            let cfg = sh.cfg();
            if let Some(f) = win::foreground() {
                match start(&cfg, &f, None) {
                    Ok(rec) => *sh.rec.lock().unwrap() = Some(rec),
                    Err(e) => eprintln!("démarrage impossible : {e}"),
                }
            }
        }
    }
    if sh.cfg().sounds {
        win::beep(true);
    }
    let st = sh.status();
    let _ = app.emit("status", st.clone());
    let _ = app.emit("media-changed", ());
    st
}

fn start(cfg: &Config, fg: &win::Foreground, pid: Option<u32>) -> std::io::Result<Rec> {
    let game = match fg.exe.trim_end_matches(".exe").trim_end_matches(".EXE") {
        "" => "Jeu".to_string(),
        g => g.to_string(),
    };
    let path = cfg.sessions_dir().join(format!("{game} {}.webm", win::local_stamp()));
    let idx = win::output_index(fg.monitor);

    // Format du son système (mix WASAPI, quasi toujours f32).
    let device = cpal::default_host().default_output_device();
    let fmt = device.as_ref().and_then(|d| d.default_output_config().ok());
    let (rate, channels) = fmt.as_ref().map(|f| (f.sample_rate().0, f.channels())).unwrap_or((48000, 2));
    let float = fmt.as_ref().is_some_and(|f| f.sample_format() == cpal::SampleFormat::F32);

    let fps = cfg.fps.to_string();
    let gop = (cfg.fps * 2).to_string();
    let mut cmd = Command::new(&cfg.ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("ddagrab=output_idx={idx}:framerate={fps}"))
        .args(["-thread_queue_size", "1024", "-f", "f32le", "-ar", &rate.to_string(), "-ac", &channels.to_string(), "-i", "pipe:0"]);
    if cfg.mic.is_empty() {
        cmd.args(["-map", "0:v", "-map", "1:a"]);
    } else {
        cmd.args(["-thread_queue_size", "1024", "-f", "dshow", "-audio_buffer_size", "50", "-i"])
            .arg(format!("audio={}", cfg.mic))
            .args(["-filter_complex", "[1:a][2:a]amix=inputs=2:duration=first:normalize=0[a]", "-map", "0:v", "-map", "[a]"]);
    }
    cmd.args(["-c:v", &cfg.encoder]);
    if cfg.encoder.contains("nvenc") {
        // Qualité constante, plafonnée pour les scènes très chargées. Mesuré sur GTA : CQ 34 ≈ 10 Mb/s, VMAF 88.
        cmd.args(["-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq", &cfg.quality.to_string(), "-b:v", "0", "-maxrate", "20M", "-bufsize", "40M"]);
    } else {
        // shortcut: réglages qualité seulement pour NVENC, à étendre si un jour GPU AMD/Intel.
        cmd.args(["-b:v", "0"]);
    }
    cmd.args(["-g", &gop, "-c:a", "libopus", "-b:a", "160k", "-ac", "2", "-shortest", "-f", "webm"]).arg(&path);
    let log = std::fs::File::create(crate::config::data_dir().join("ffmpeg.log"))?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log)
        .creation_flags(NO_WINDOW | BELOW_NORMAL)
        .spawn()?;

    let stdin = child.stdin.take().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let s = stop.clone();
    let audio = std::thread::spawn(move || audio_pump(stdin, s, started, rate, channels as usize, float));
    Ok(Rec { child, stop, audio: Some(audio), path, started, since: now(), markers: vec![], pid, game })
}

/// Envoie le son système à ffmpeg, calé sur l'horloge : bouche les silences, rogne la dérive.
fn audio_pump(mut out: ChildStdin, stop: Arc<AtomicBool>, start: Instant, rate: u32, ch: usize, float: bool) {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<f32>>();
    let stream = float
        .then(|| cpal::default_host().default_output_device())
        .flatten()
        .and_then(|d| {
            let cfg = d.default_output_config().ok()?.config();
            // Un flux d'entrée sur un périphérique de sortie = loopback WASAPI.
            d.build_input_stream(&cfg, move |data: &[f32], _: &_| drop(tx.send(data.to_vec())), |e| eprintln!("audio : {e}"), None).ok()
        });
    if let Some(s) = &stream {
        let _ = s.play();
    }
    let slack = rate as u64 / 20; // 50 ms de marge
    let mut written: u64 = 0;
    let mut buf: Vec<f32> = Vec::with_capacity(rate as usize * ch);
    let mut bytes: Vec<u8> = Vec::with_capacity(rate as usize * ch * 4);
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(10));
        buf.extend(rx.try_iter().flatten());
        let target = (start.elapsed().as_secs_f64() * rate as f64) as u64;
        let have = (buf.len() / ch) as u64;
        if written + have > target + slack {
            let excess = ((written + have - target) as usize).min(have as usize);
            buf.drain(..excess * ch);
        }
        if written + (buf.len() / ch) as u64 + 2 * slack < target {
            // Rien ne joue (le loopback se tait) : silence jusqu'à l'heure actuelle.
            buf.resize(((target - written - slack / 2) as usize) * ch, 0.0);
        }
        bytes.clear();
        buf.iter().for_each(|s| bytes.extend_from_slice(&s.to_le_bytes()));
        if out.write_all(&bytes).is_err() {
            break;
        }
        written += (buf.len() / ch) as u64;
        buf.clear();
    }
    // `out` est fermé ici : avec -shortest, ffmpeg finalise proprement le fichier.
}

/// Arrête ffmpeg proprement puis découpe les clips marqués, vignette, quota.
pub fn finish(app: &AppHandle, sh: &Shared, mut rec: Rec) {
    rec.stop.store(true, Ordering::Relaxed);
    if let Some(h) = rec.audio.take() {
        let _ = h.join();
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while !matches!(rec.child.try_wait(), Ok(Some(_))) {
        if Instant::now() > deadline {
            let _ = rec.child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = app.emit("status", sh.status());
    let cfg = sh.cfg();
    let duration = rec.started.elapsed().as_secs_f64();
    if !rec.path.exists() {
        return;
    }
    media::write_meta(&rec.path, &media::Meta { duration, markers: rec.markers.clone(), game: rec.game.clone() });
    media::make_thumb(&cfg, &rec.path, duration);
    for (i, m) in rec.markers.iter().enumerate() {
        let start = (m - cfg.clip_before).max(0.0);
        let end = (m + cfg.clip_after).min(duration);
        let name = format!("{} clip {}", rec.game, i + 1);
        let stem = rec.path.file_stem().unwrap_or_default().to_string_lossy();
        let _ = media::export(&cfg, &rec.path, start, end, None, "copy", &format!("{name} {}", &stem[stem.len().saturating_sub(19)..]));
    }
    media::enforce_quota(&cfg, Some(&rec.path));
    let _ = app.emit("media-changed", ());
}
