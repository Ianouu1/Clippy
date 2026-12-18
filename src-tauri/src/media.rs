//! Fichiers vidéo : liste, métadonnées (.clippy/), vignettes, export (découpe/recadrage), quota.
use crate::config::Config;
use crate::recorder::NO_WINDOW;
use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub duration: f64,
    pub markers: Vec<f64>,
    pub game: String,
    /// Noms des pistes audio (vide = une seule piste).
    pub tracks: Vec<String>,
    /// false tant que l'enregistrement tourne : si on le retrouve ainsi au démarrage, il a été interrompu.
    pub complete: bool,
    /// Favori : jamais supprimé par le nettoyage automatique (âge ou quota).
    pub favorite: bool,
    /// Passages de la session déjà transformés en clips (début, fin), pour repérer les repères oubliés.
    pub clipped: Vec<(f64, f64)>,
    /// Repères automatiques (pics de son), calculés à la première ouverture dans l'éditeur.
    pub auto: Option<Vec<f64>>,
    /// Date de mise dans « Supprimés récemment » (secondes Unix), 0 = pas supprimé.
    pub deleted: u64,
    /// Clip tiré d'une session : (date de fin de la session, début, fin dans la session), pour le ranger avec sa partie.
    pub from: Option<(u64, f64, f64)>,
}

impl Default for Meta {
    fn default() -> Self {
        Meta { duration: 0.0, markers: vec![], game: String::new(), tracks: vec![], complete: true, favorite: false, clipped: vec![], auto: None, deleted: 0, from: None }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    path: PathBuf,
    name: String,
    size: u64,
    modified: u64,
    duration: f64,
    thumb: Option<PathBuf>,
    markers: Vec<f64>,
    game: String,
    tracks: Vec<String>,
    favorite: bool,
    recording: bool,
    /// Repères qu'aucun clip ne couvre.
    unclipped: usize,
    clipped: Vec<(f64, f64)>,
    from: Option<(u64, f64, f64)>,
    deleted: u64,
}

#[derive(Deserialize, Clone)]
pub struct Crop {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn side(path: &Path, ext: &str) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new(".")).join(".clippy");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("{}.{ext}", path.file_name().unwrap_or_default().to_string_lossy()))
}

pub fn write_meta(path: &Path, m: &Meta) {
    let _ = std::fs::write(side(path, "json"), serde_json::to_vec(m).unwrap_or_default());
}

pub fn read_meta(path: &Path) -> Meta {
    std::fs::read(side(path, "json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn ffmpeg(cfg: &Config) -> Command {
    let mut c = Command::new(&cfg.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y"]).stdin(Stdio::null()).stdout(Stdio::null()).creation_flags(NO_WINDOW);
    c
}

/// Premier encodeur de la liste qui marche vraiment sur ce PC (essai sur une image), retenu pour la suite.
fn pick_encoder(cfg: &Config, list: &[&str]) -> String {
    static SEEN: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(vec![]);
    let key = list.join(",");
    if let Some((_, e)) = SEEN.lock().unwrap().iter().find(|s| s.0 == key) {
        return e.clone();
    }
    let ok = |e: &&&str| {
        let mut c = ffmpeg(cfg);
        c.args(["-f", "lavfi", "-i", "color=s=256x256", "-frames:v", "1", "-pix_fmt", "yuv420p", "-c:v", e, "-f", "null", "-"]);
        run(c).is_ok()
    };
    let e = list.iter().find(ok).unwrap_or(&list[list.len() - 1]).to_string();
    SEEN.lock().unwrap().push((key, e.clone()));
    e
}

fn run(mut c: Command) -> Result<(), String> {
    let out = c.stderr(Stdio::piped()).output().map_err(|e| format!("ffmpeg introuvable : {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("ffmpeg a échoué").to_string())
    }
}

pub fn make_thumb(cfg: &Config, path: &Path, duration: f64) {
    let mut c = ffmpeg(cfg);
    c.args(["-ss", &format!("{:.2}", (duration / 2.0).min(5.0))]).arg("-i").arg(path);
    c.args(["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "4"]).arg(side(path, "jpg"));
    let _ = run(c);
}

pub fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect::<String>().trim().to_string()
}

/// Limite d'envoi de Discord sans abonnement (10 Mo), avec de la marge.
const DISCORD_BYTES: f64 = 9.5e6;

/// Crée un clip à partir de morceaux `(fichier, début, fin)` mis bout à bout (concat de ffmpeg).
/// `mode` : copy (instantané, toutes les pistes), h264 (compatible), av1 (léger),
/// discord (H.264 sous 10 Mo, dans un dossier temporaire hors de la liste, copié dans le presse-papiers),
/// gif (dans Captures, copié aussi).
/// `tracks` : pistes audio à mélanger `(indice ≥ 1, volume)` ; None = piste 0 (tout).
pub fn export(cfg: &Config, parts: &[(PathBuf, f64, f64)], crop: Option<Crop>, mode: &str, name: &str, tracks: Option<&[(usize, f64)]>, game: &str) -> Result<PathBuf, String> {
    let duration: f64 = parts.iter().map(|p| p.2 - p.1).sum();
    if parts.is_empty() || parts.iter().any(|p| p.2 <= p.1) {
        return Err("Sélection vide".into());
    }
    let src_ext = parts[0].0.extension().and_then(|e| e.to_str()).unwrap_or("webm").to_string();
    let ext = match mode {
        "copy" => src_ext.as_str(),
        "h264" | "discord" => "mp4",
        "gif" => "gif",
        _ => "webm",
    };
    let dir = match mode {
        "gif" => captures_dir(cfg)?,
        "discord" => share_dir()?,
        _ => cfg.clips_dir(),
    };
    let mut name = clean_name(name);
    if name.is_empty() {
        name = format!("Clip {}", crate::win::local_stamp());
    }
    let mut out = dir.join(format!("{name}.{ext}"));
    if mode == "discord" {
        let _ = std::fs::remove_file(&out); // copie jetable : on remplace la précédente
    }
    for i in 2.. {
        if !out.exists() {
            break;
        }
        out = dir.join(format!("{name} ({i}).{ext}"));
    }
    let list = std::env::temp_dir().join(format!("clippy-{}-{}.txt", std::process::id(), crate::win::local_stamp().replace(' ', "_")));
    let text: String = parts
        .iter()
        .map(|(f, s, e)| format!("file '{}'\ninpoint {s:.3}\noutpoint {e:.3}\n", f.display().to_string().replace('\'', "'\\''")))
        .collect();
    std::fs::write(&list, text).map_err(|e| e.to_string())?;
    let crop = crop.filter(|_| mode != "copy").map(|k| format!("crop={}:{}:{}:{}", k.w & !1, k.h & !1, k.x & !1, k.y & !1));
    let mut res = run(encode(cfg, &list, &out, crop.as_deref(), mode, tracks, duration, 1.0));
    if mode == "discord" && res.is_ok() {
        // Débit constant visé, mais l'encodeur peut déborder un peu : on refait une passe plus basse.
        let size = std::fs::metadata(&out).map(|m| m.len() as f64).unwrap_or(0.0);
        if size > DISCORD_BYTES {
            res = run(encode(cfg, &list, &out, crop.as_deref(), mode, tracks, duration, 0.95 * DISCORD_BYTES / size));
        }
    }
    let _ = std::fs::remove_file(&list);
    res?;
    if !matches!(mode, "gif" | "discord") {
        let tracks = if mode == "copy" { read_meta(&parts[0].0).tracks } else { vec![] };
        write_meta(&out, &Meta { duration, game: game.to_string(), tracks, ..Default::default() });
        make_thumb(cfg, &out, duration);
    }
    if matches!(mode, "discord" | "gif") {
        copy_file_to_clipboard(&out);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn encode(cfg: &Config, list: &Path, out: &Path, crop: Option<&str>, mode: &str, tracks: Option<&[(usize, f64)]>, duration: f64, factor: f64) -> Command {
    let mut c = ffmpeg(cfg);
    if mode != "copy" {
        c.args(["-hwaccel", "auto"]);
    }
    c.args(["-f", "concat", "-safe", "0", "-i"]).arg(list);
    let mut vf: Vec<String> = crop.map(String::from).into_iter().collect();
    // Discord : débit vidéo = ce qui reste de 9,5 Mo une fois l'audio (96 kb/s) compté.
    let vbit = ((DISCORD_BYTES * 8.0 * factor / duration.max(1.0)) - 96_000.0).max(100_000.0) as u64;
    match mode {
        "discord" if vbit < 1_500_000 => vf.extend(["fps=30".into(), "scale=-2:'min(480,ih)'".into()]),
        "discord" if vbit < 4_000_000 => vf.push("scale=-2:'min(720,ih)'".into()),
        "gif" => vf.push("fps=15,scale='min(480,iw)':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4".into()),
        _ => {}
    }
    if !vf.is_empty() {
        c.args(["-vf", &vf.join(",")]);
    }
    if mode == "copy" {
        c.args(["-map", "0", "-c", "copy", "-avoid_negative_ts", "make_zero"]);
    } else {
        c.args(["-map", "0:v:0"]);
        match tracks {
            _ if mode == "gif" => drop(c.arg("-an")),
            None => drop(c.args(["-map", "0:a:0?"])),
            Some([]) => drop(c.arg("-an")),
            Some(list) => {
                let vols: String = list.iter().enumerate().map(|(k, (t, v))| format!("[0:a:{t}]volume={v:.2}[x{k}];")).collect();
                let ins: String = (0..list.len()).map(|k| format!("[x{k}]")).collect();
                c.args(["-filter_complex", &format!("{vols}{ins}amix=inputs={}:normalize=0[mix]", list.len()), "-map", "[mix]"]);
            }
        }
    }
    let h264 = pick_encoder(cfg, &[&cfg.encoder.replace("av1", "h264"), "h264_nvenc", "h264_amf", "h264_qsv", "libx264"]);
    let nvenc = h264.contains("nvenc");
    match mode {
        "copy" => {}
        "gif" => drop(c.args(["-loop", "0"])),
        "h264" => {
            c.args(["-c:v", &h264]);
            match h264.as_str() {
                _ if nvenc => drop(c.args(["-preset", "p6", "-tune", "hq", "-rc", "vbr", "-cq", "21", "-b:v", "0"])),
                "libx264" => drop(c.args(["-preset", "medium", "-crf", "20"])),
                _ => drop(c.args(["-b:v", "20M"])),
            }
            c.args(["-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
        }
        "discord" => {
            let b = vbit.to_string();
            c.args(["-c:v", &h264, "-b:v", &b, "-maxrate", &b, "-bufsize", &b]);
            if nvenc {
                c.args(["-preset", "p6", "-rc", "cbr"]);
            }
            c.args(["-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "96k", "-movflags", "+faststart"]);
        }
        _ => {
            let av1 = pick_encoder(cfg, &[&cfg.encoder, "av1_nvenc", "av1_amf", "av1_qsv", "libsvtav1"]);
            c.args(["-c:v", &av1]);
            match av1.as_str() {
                a if a.contains("nvenc") => drop(c.args(["-preset", "p6", "-tune", "hq", "-rc", "vbr", "-cq", &cfg.quality.to_string(), "-b:v", "0"])),
                "libsvtav1" => drop(c.args(["-preset", "8", "-crf", &cfg.quality.to_string()])),
                _ => drop(c.args(["-b:v", "8M"])),
            }
            c.args(["-c:a", "libopus", "-b:a", "160k"]);
        }
    }
    c.arg(out);
    c
}

/// Met le fichier dans le presse-papiers (comme un Ctrl+C dans l'Explorateur) : il se colle dans Discord.
fn copy_file_to_clipboard(path: &Path) {
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "Set-Clipboard -LiteralPath $env:CLIPPY_FILE"])
        .env("CLIPPY_FILE", path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .status();
}

/// Copies « Discord » : dossier temporaire, vidé de ce qui a plus d'un jour.
fn share_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("Clippy Discord");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 86_400) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(dir)
}

/// Clip entier prêt pour Discord dans le presse-papiers : le fichier lui-même s'il passe déjà
/// (MP4 sous 10 Mo), sinon une copie réencodée hors de la liste des clips.
pub fn share_discord(cfg: &Config, path: &Path) -> Result<(), String> {
    let small = std::fs::metadata(path).map(|m| m.len() as f64 <= DISCORD_BYTES).unwrap_or(false);
    if small && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
        copy_file_to_clipboard(path);
        return Ok(());
    }
    let meta = read_meta(path);
    if meta.duration <= 0.0 {
        return Err("Durée inconnue".into());
    }
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    export(cfg, &[(path.to_path_buf(), 0.0, meta.duration)], None, "discord", &name, None, &meta.game).map(drop)
}

fn captures_dir(cfg: &Config) -> Result<PathBuf, String> {
    let dir = PathBuf::from(&cfg.videos_dir).join("Captures");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Image PNG (sans perte) de la vidéo à `t` secondes, recadrée si besoin, dans le dossier Captures.
pub fn snapshot(cfg: &Config, src: &Path, t: f64, crop: Option<Crop>) -> Result<PathBuf, String> {
    let dir = captures_dir(cfg)?;
    let stem = src.file_stem().unwrap_or_default().to_string_lossy();
    let ms = (t.max(0.0) * 1000.0) as u64;
    let base = format!("{stem} {}-{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000);
    let mut out = dir.join(format!("{base}.png"));
    for i in 2.. {
        if !out.exists() {
            break;
        }
        out = dir.join(format!("{base} ({i}).png"));
    }
    let mut c = ffmpeg(cfg);
    // -ss avant -i : saut rapide puis décodage jusqu'à l'image exacte.
    c.args(["-ss", &format!("{t:.3}"), "-i"]).arg(src).args(["-frames:v", "1"]);
    if let Some(k) = crop {
        c.args(["-vf", &format!("crop={}:{}:{}:{}", k.w, k.h, k.x, k.y)]);
    }
    c.arg(&out);
    run(c)?;
    Ok(out)
}

fn ffprobe(cfg: &Config) -> Command {
    // ffprobe est livré à côté de ffmpeg.
    let mut c = Command::new(cfg.ffmpeg.replace("ffmpeg", "ffprobe"));
    c.stdin(Stdio::null()).stderr(Stdio::null()).creation_flags(NO_WINDOW);
    c
}

pub fn probe_duration(cfg: &Config, path: &Path) -> Option<f64> {
    let out = ffprobe(cfg).args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(path).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

fn audio_track_count(cfg: &Config, path: &Path) -> usize {
    let out = ffprobe(cfg).args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0"]).arg(path).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).lines().count()).unwrap_or(0)
}

/// Reconstruit l'index d'une vidéo coupée net (crash, PC éteint) : copie sans réencodage, quelques secondes.
pub fn repair(cfg: &Config, path: &Path) {
    let tmp = path.with_extension(format!("repair.{}", path.extension().and_then(|e| e.to_str()).unwrap_or("webm")));
    let mut c = ffmpeg(cfg);
    c.arg("-i").arg(path).args(["-map", "0", "-c", "copy"]).arg(&tmp);
    c.creation_flags(NO_WINDOW | 0x4000);
    if run(c).is_ok() && std::fs::rename(&tmp, path).is_ok() {
        let mut m = read_meta(path);
        m.duration = probe_duration(cfg, path).unwrap_or(m.duration);
        if m.tracks.is_empty() {
            match audio_track_count(cfg, path) {
                n if n == crate::audio::TRACKS.len() => m.tracks = crate::audio::TRACKS.map(String::from).to_vec(),
                n if n == crate::audio::SLOTS => m.tracks = crate::audio::base_labels(),
                _ => {}
            }
        }
        m.complete = true;
        write_meta(path, &m);
        make_thumb(cfg, path, m.duration);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Au démarrage : répare les sessions restées "en cours" (Clippy ou le PC coupés pendant l'enregistrement).
pub fn repair_all(cfg: &Config) -> usize {
    // Tampons de clips laissés par une session coupée net.
    for d in std::fs::read_dir(cfg.sessions_dir().join(".clippy")).into_iter().flatten().flatten() {
        if d.file_name().to_string_lossy().starts_with("ring") {
            let _ = std::fs::remove_dir_all(d.path());
        }
    }
    let todo: Vec<_> = list_dir(&cfg.sessions_dir(), None).into_iter().filter(|m| !side(&m.path, "json").exists() || !read_meta(&m.path).complete).collect();
    for m in &todo {
        let mut meta = read_meta(&m.path);
        if meta.game.is_empty() {
            meta.game = m.name.rsplitn(3, ' ').nth(2).unwrap_or("Jeu").to_string();
            meta.complete = false;
            write_meta(&m.path, &meta);
        }
        repair(cfg, &m.path);
    }
    todo.len()
}

/// Pistes audio séparées pour l'aperçu de l'éditeur (copie sans réencodage, mise en cache).
/// Une entrée par piste du fichier ; None pour une piste d'appli jamais attribuée (silence).
pub fn extract_tracks(cfg: &Config, path: &Path) -> Vec<(String, Option<PathBuf>)> {
    let labels = read_meta(path).tracks;
    if labels.len() <= 1 {
        return vec![];
    }
    labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| {
            if label.is_empty() {
                return (label, None);
            }
            let out = side(path, &format!("a{i}.webm"));
            let ok = out.exists() || {
                let tmp = side(path, &format!("a{i}.tmp.webm"));
                let mut c = ffmpeg(cfg);
                c.arg("-i").arg(path).args(["-map", &format!("0:a:{i}"), "-c", "copy", "-vn"]).arg(&tmp);
                run(c).is_ok() && std::fs::rename(&tmp, &out).is_ok()
            };
            (label, ok.then_some(out))
        })
        .collect()
}

pub fn set_favorite(path: &Path, on: bool) {
    let mut m = read_meta(path);
    m.favorite = on;
    write_meta(path, &m);
}

/// Nombre de repères hors de tout passage clippé (une seconde de marge de chaque côté).
fn unclipped(markers: &[f64], clipped: &[(f64, f64)]) -> usize {
    markers.iter().filter(|&&t| !clipped.iter().any(|&(s, e)| t >= s - 1.0 && t <= e + 1.0)).count()
}

pub fn set_from(path: &Path, from: (u64, f64, f64)) {
    let mut m = read_meta(path);
    m.from = Some(from);
    write_meta(path, &m);
}

pub fn add_clipped(path: &Path, ranges: &[(f64, f64)]) {
    let mut m = read_meta(path);
    m.clipped.extend_from_slice(ranges);
    write_meta(path, &m);
}

fn clean_times(mut v: Vec<f64>) -> Vec<f64> {
    v.retain(|m| m.is_finite() && *m >= 0.0);
    v.sort_by(|a, b| a.total_cmp(b));
    v
}

pub fn set_markers(path: &Path, markers: Vec<f64>, auto: Option<Vec<f64>>) {
    let mut m = read_meta(path);
    m.markers = clean_times(markers);
    if let Some(a) = auto {
        m.auto = Some(clean_times(a));
    }
    write_meta(path, &m);
}

/// Niveau sonore (dB) par dixième de seconde : piste « Tout » pour la forme d'onde,
/// et piste « Micro » pour les repères automatiques (les cris), sinon « Tout » aussi.
/// Mis en cache : `.wave` (forme d'onde) et `auto` dans les métadonnées.
pub fn waveform(cfg: &Config, path: &Path) -> Result<(Vec<u8>, Vec<f64>), String> {
    use std::io::Read;
    // « wave2 » : règle des repères auto changée le 17/12/2026, les anciens caches sont recalculés.
    let cache = side(path, "wave2");
    let mut meta = read_meta(path);
    if let (Ok(peaks), Some(auto)) = (std::fs::read(&cache), meta.auto.clone()) {
        return Ok((peaks, auto));
    }
    const RATE: usize = 4000;
    const BUCKET: usize = RATE / 10;
    let mic = meta.tracks.iter().position(|l| l == "Micro");
    let graph = match mic {
        Some(i) => format!("[0:a:0][0:a:{i}]amerge=inputs=2,pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c2+0.5*c3[o]"),
        None => "[0:a:0]pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1[o]".into(),
    };
    let mut c = ffmpeg(cfg);
    c.arg("-i").arg(path).args(["-filter_complex", &graph, "-map", "[o]", "-ar", &RATE.to_string(), "-f", "s16le", "-"]);
    let mut child = c.stdout(Stdio::piped()).spawn().map_err(|e| format!("ffmpeg introuvable : {e}"))?;
    let mut out = child.stdout.take().ok_or("ffmpeg")?;
    let (mut all, mut voice) = (vec![], vec![]);
    let (mut e0, mut e1, mut n) = (0.0f64, 0.0f64, 0usize);
    let mut buf = vec![0u8; 64 * 1024];
    let mut rest: Vec<u8> = vec![];
    let db = |e: f64| (10.0 * (e / BUCKET as f64 / (32768.0 * 32768.0)).max(1e-10).log10()) as f32;
    loop {
        let k = out.read(&mut buf).map_err(|e| e.to_string())?;
        if k == 0 {
            break;
        }
        rest.extend_from_slice(&buf[..k]);
        let whole = rest.len() / 4 * 4;
        for f in rest[..whole].chunks_exact(4) {
            let (a, b) = (i16::from_le_bytes([f[0], f[1]]) as f64, i16::from_le_bytes([f[2], f[3]]) as f64);
            e0 += a * a;
            e1 += b * b;
            n += 1;
            if n == BUCKET {
                all.push(db(e0));
                voice.push(db(e1));
                (e0, e1, n) = (0.0, 0.0, 0);
            }
        }
        rest.drain(..whole);
    }
    let _ = child.wait();
    if all.is_empty() {
        return Err("Pas de son".into());
    }
    // Repères auto calculés une seule fois : seule la forme d'onde est refaite, les repères supprimés ne reviennent pas.
    // Rien au micro (muet, ou pas de cri) : pics du son de la partie.
    let auto = meta.auto.clone().unwrap_or_else(|| Some(auto_markers(&voice)).filter(|a| !a.is_empty()).unwrap_or_else(|| auto_markers(&all)));
    let peaks: Vec<u8> = all.iter().map(|&d| ((d + 60.0).clamp(0.0, 60.0) / 60.0 * 255.0) as u8).collect();
    let _ = std::fs::write(&cache, &peaks);
    meta.auto = Some(auto.clone());
    write_meta(path, &meta);
    Ok((peaks, auto))
}

/// Forme d'onde de chaque piste (même échelle que `waveform` : 0-255 = -60…0 dB par dixième de seconde),
/// indexée comme `Meta.tracks` ; vide pour la piste 0 (déjà dans `waveform`) et les emplacements inutilisés.
/// Un seul décodage pour toutes les pistes (amerge), mis en cache dans `.tracks`.
pub fn track_waves(cfg: &Config, path: &Path) -> Result<Vec<Vec<u8>>, String> {
    use std::io::Read;
    let labels = read_meta(path).tracks;
    let mut out = vec![vec![]; labels.len()];
    let idx: Vec<usize> = (1..labels.len()).filter(|&i| !labels[i].is_empty()).collect();
    if idx.is_empty() {
        return Ok(out);
    }
    let cache = side(path, "tracks");
    if let Some(v) = std::fs::read(&cache).ok().and_then(|b| serde_json::from_slice::<Vec<Vec<u8>>>(&b).ok()).filter(|v| v.len() == out.len()) {
        return Ok(v);
    }
    const RATE: usize = 4000;
    const BUCKET: usize = RATE / 10;
    let k = idx.len();
    // Chaque piste est stéréo : on la ramène à un canal, k canaux entrelacés en sortie.
    let ins: String = idx.iter().map(|i| format!("[0:a:{i}]")).collect();
    let pans: String = (0..k).map(|j| format!("|c{j}=0.5*c{}+0.5*c{}", 2 * j, 2 * j + 1)).collect();
    let graph = if k == 1 { format!("{ins}pan=mono{pans}[o]") } else { format!("{ins}amerge=inputs={k},pan={k}c{pans}[o]") };
    let mut c = ffmpeg(cfg);
    c.arg("-i").arg(path).args(["-filter_complex", &graph, "-map", "[o]", "-ar", &RATE.to_string(), "-f", "s16le", "-"]);
    let mut child = c.stdout(Stdio::piped()).spawn().map_err(|e| format!("ffmpeg introuvable : {e}"))?;
    let mut pipe = child.stdout.take().ok_or("ffmpeg")?;
    let (mut e, mut n) = (vec![0f64; k], 0usize);
    let (mut buf, mut rest) = (vec![0u8; 64 * 1024], vec![]);
    let frame = 2 * k;
    loop {
        let got = pipe.read(&mut buf).map_err(|e| e.to_string())?;
        if got == 0 {
            break;
        }
        rest.extend_from_slice(&buf[..got]);
        let whole = rest.len() / frame * frame;
        for f in rest[..whole].chunks_exact(frame) {
            for (j, s) in f.chunks_exact(2).enumerate() {
                let x = i16::from_le_bytes([s[0], s[1]]) as f64;
                e[j] += x * x;
            }
            n += 1;
            if n == BUCKET {
                for (j, &i) in idx.iter().enumerate() {
                    let d = 10.0 * (e[j] / BUCKET as f64 / (32768.0 * 32768.0)).max(1e-10).log10();
                    out[i].push(((d + 60.0).clamp(0.0, 60.0) / 60.0 * 255.0) as u8);
                }
                (e, n) = (vec![0f64; k], 0);
            }
        }
        rest.drain(..whole);
    }
    let _ = child.wait();
    if out[idx[0]].is_empty() {
        return Err("Pas de son".into());
    }
    let _ = std::fs::write(&cache, serde_json::to_vec(&out).unwrap_or_default());
    Ok(out)
}

/// Pics de son nets (niveau sur 1 s au-dessus du 90e centile de la session + 10 dB),
/// au plus un toutes les 45 s et un par tranche de 5 min. `db` : niveau par dixième de seconde.
fn auto_markers(db: &[f32]) -> Vec<f64> {
    let n = db.len();
    let mut pre = vec![0.0f64; n + 1];
    for (i, &d) in db.iter().enumerate() {
        pre[i + 1] = pre[i] + 10f64.powf(d as f64 / 10.0);
    }
    let st: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(5), (i + 5).min(n));
            10.0 * ((pre[b] - pre[a]) / (b - a) as f64).max(1e-10).log10()
        })
        .collect();
    let mut active: Vec<f64> = st.iter().copied().filter(|&d| d > -60.0).collect();
    if active.len() < 100 {
        return vec![];
    }
    active.sort_by(|a, b| a.total_cmp(b));
    let thr = (active[active.len() * 9 / 10] + 10.0).max(-30.0);
    let mut cand: Vec<usize> = (0..n).filter(|&i| st[i] >= thr).collect();
    cand.sort_by(|&a, &b| st[b].total_cmp(&st[a]));
    let max = n / 3000 + 1;
    let mut picked: Vec<usize> = vec![];
    for i in cand {
        if picked.len() >= max {
            break;
        }
        if picked.iter().all(|&p| p.abs_diff(i) >= 450) {
            picked.push(i);
        }
    }
    picked.sort();
    picked.into_iter().map(|i| i as f64 / 10.0).collect()
}

fn list_dir(dir: &Path, recording: Option<&Path>) -> Vec<Media> {
    let mut v: Vec<Media> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let ext = path.extension()?.to_str()?.to_lowercase();
            if !matches!(ext.as_str(), "webm" | "mp4" | "mkv") {
                return None;
            }
            let md = e.metadata().ok()?;
            let meta = read_meta(&path);
            let thumb = Some(side(&path, "jpg")).filter(|t| t.exists());
            Some(Media {
                name: path.file_stem()?.to_string_lossy().into(),
                size: md.len(),
                modified: md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs(),
                duration: meta.duration,
                thumb,
                unclipped: unclipped(&meta.markers, &meta.clipped),
                clipped: meta.clipped,
                from: meta.from,
                markers: meta.markers,
                game: meta.game,
                tracks: meta.tracks,
                favorite: meta.favorite,
                deleted: meta.deleted,
                recording: recording == Some(path.as_path()),
                path,
            })
        })
        .collect();
    v.sort_by(|a, b| b.modified.cmp(&a.modified));
    v
}

pub fn list(cfg: &Config, recording: Option<&Path>) -> (Vec<Media>, Vec<Media>) {
    (list_dir(&cfg.sessions_dir(), recording), list_dir(&cfg.clips_dir(), recording))
}

/// « Supprimés récemment » : sessions et clips mêlés, le dernier supprimé en premier.
pub fn list_trash(cfg: &Config) -> Vec<Media> {
    let mut v = list_dir(&cfg.trash_dir().join("Sessions"), None);
    v.extend(list_dir(&cfg.trash_dir().join("Clips"), None));
    v.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    v
}

/// Durée de vie dans « Supprimés récemment ».
pub const TRASH_DAYS: u32 = 30;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Déplace la vidéo et ses fichiers annexes dans `dir`, sans écraser (« nom (2) »).
fn move_to(path: &Path, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("webm");
    let mut to = dir.join(format!("{stem}.{ext}"));
    for i in 2.. {
        if !to.exists() {
            break;
        }
        to = dir.join(format!("{stem} ({i}).{ext}"));
    }
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    for e in side_exts() {
        let _ = std::fs::rename(side(path, &e), side(&to, &e));
    }
    Ok(to)
}

/// Met une session ou un clip dans « Supprimés récemment » (même sous-dossier que d'origine).
pub fn trash(cfg: &Config, path: &Path) -> Result<PathBuf, String> {
    let kind = if path.starts_with(cfg.sessions_dir()) { "Sessions" } else { "Clips" };
    let to = move_to(path, &cfg.trash_dir().join(kind))?;
    let mut m = read_meta(&to);
    m.deleted = now();
    write_meta(&to, &m);
    Ok(to)
}

/// Remet un élément de « Supprimés récemment » à sa place.
/// Découpe sur place : `new` (le clip coupé) prend le nom, le favori et les repères (recalés) de `orig`,
/// qui part dans « Supprimés récemment ». Rend le chemin final.
pub fn replace_clip(cfg: &Config, orig: &Path, new: &Path, start: f64, end: f64) -> Result<PathBuf, String> {
    let old = read_meta(orig);
    trash(cfg, orig)?;
    let to = orig.with_extension(new.extension().unwrap_or_default());
    let to = if to.exists() || std::fs::rename(new, &to).is_err() {
        new.to_path_buf()
    } else {
        side_exts().for_each(|e| drop(std::fs::rename(side(new, &e), side(&to, &e))));
        to
    };
    let mut m = read_meta(&to);
    m.favorite = old.favorite;
    m.markers = old.markers.iter().filter(|&&t| t >= start && t <= end).map(|t| t - start).collect();
    write_meta(&to, &m);
    Ok(to)
}

pub fn restore(cfg: &Config, path: &Path) -> Result<PathBuf, String> {
    let dir = if path.parent() == Some(cfg.trash_dir().join("Sessions").as_path()) { cfg.sessions_dir() } else { cfg.clips_dir() };
    let to = move_to(path, &dir)?;
    let mut m = read_meta(&to);
    m.deleted = 0;
    write_meta(&to, &m);
    Ok(to)
}

/// Plus vieux que `days` jours (0 = jamais) ?
fn expired(modified: u64, now: u64, days: u32) -> bool {
    days > 0 && now.saturating_sub(modified) >= days as u64 * 86_400
}

/// Nettoyage automatique (démarrage, fin de session) : sessions puis clips trop vieux, puis quota.
/// Les favoris et l'enregistrement en cours ne sont jamais touchés. Renvoie le nombre de fichiers supprimés.
pub fn cleanup(cfg: &Config, keep: Option<&Path>) -> usize {
    let now = now();
    let mut n = 0;
    // Sessions : effacement définitif (comme le quota). Clips : « Supprimés récemment », on peut encore les récupérer.
    for (dir, days, to_trash) in [(cfg.sessions_dir(), cfg.session_max_days, false), (cfg.clips_dir(), cfg.clip_max_days, true)] {
        for m in list_dir(&dir, keep) {
            if !m.favorite && !m.recording && keep != Some(m.path.as_path()) && expired(m.modified, now, days) {
                if to_trash {
                    let _ = trash(cfg, &m.path);
                } else {
                    remove(&m.path);
                }
                n += 1;
            }
        }
    }
    // Supprimés depuis plus de 30 jours : effacés pour de bon (sans date connue : gardés).
    for m in list_trash(cfg) {
        if m.deleted > 0 && expired(m.deleted, now, TRASH_DAYS) {
            remove(&m.path);
            n += 1;
        }
    }
    n + enforce_quota(cfg, keep)
}

/// Au-delà de la limite, efface d'abord les sessions de « Supprimés récemment » (les plus anciennement supprimées),
/// puis les sessions les plus anciennes (hors favoris). Les clips ne sont jamais touchés.
fn enforce_quota(cfg: &Config, keep: Option<&Path>) -> usize {
    let mut sessions = list_dir(&cfg.sessions_dir(), keep);
    let mut trashed = list_dir(&cfg.trash_dir().join("Sessions"), None);
    trashed.sort_by(|a, b| b.deleted.cmp(&a.deleted)); // pop() = la plus anciennement supprimée
    let limit = (cfg.max_storage_gb * 1e9) as u64;
    let mut total: u64 = sessions.iter().chain(&trashed).map(|m| m.size).sum();
    let mut n = 0;
    while total > limit {
        let Some(old) = trashed.pop().or_else(|| sessions.pop()) else { break };
        if old.recording || (old.favorite && old.deleted == 0) || keep == Some(old.path.as_path()) {
            continue;
        }
        total -= old.size;
        remove(&old.path);
        n += 1;
    }
    n
}

fn side_exts() -> impl Iterator<Item = String> {
    ["json", "jpg", "wave", "wave2", "tracks"].into_iter().map(String::from).chain((0..8).map(|i| format!("a{i}.webm")))
}

/// Effacement définitif de la vidéo et de ses fichiers annexes.
pub fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
    side_exts().for_each(|e| drop(std::fs::remove_file(side(path, &e))));
}

pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let name = clean_name(new_name);
    if name.is_empty() {
        return Err("Nom vide".into());
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("webm");
    let to = path.with_file_name(format!("{name}.{ext}"));
    if to.exists() {
        return Err("Un fichier porte déjà ce nom".into());
    }
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    for s in side_exts() {
        let _ = std::fs::rename(side(path, &s), side(&to, &s));
    }
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_clip_keeps_name_and_shifts_markers() {
        let root = std::env::temp_dir().join(format!("clippy-trim-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ..Default::default() };
        let (orig, new) = (cfg.clips_dir().join("Ace.webm"), cfg.clips_dir().join("Ace (2).mp4"));
        std::fs::write(&orig, b"old").unwrap();
        std::fs::write(&new, b"new").unwrap();
        write_meta(&orig, &Meta { markers: vec![5.0, 12.0, 40.0], favorite: true, ..Default::default() });
        let out = replace_clip(&cfg, &orig, &new, 10.0, 30.0).unwrap();
        assert_eq!(out, cfg.clips_dir().join("Ace.mp4"));
        assert_eq!(std::fs::read(&out).unwrap(), b"new");
        let m = read_meta(&out);
        assert!(m.favorite);
        assert_eq!(m.markers, vec![2.0]);
        assert!(!orig.exists() && cfg.trash_dir().join("Clips").join("Ace.webm").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore] // CLIPPY_TRACK_FILE=<session.webm> cargo test track_waves_real -- --ignored --nocapture
    fn track_waves_real() {
        let p = PathBuf::from(std::env::var("CLIPPY_TRACK_FILE").unwrap());
        let _ = std::fs::remove_file(side(&p, "tracks"));
        let t = std::time::Instant::now();
        let w = track_waves(&Config::default(), &p).unwrap();
        let labels = read_meta(&p).tracks;
        for (l, v) in labels.iter().zip(&w) {
            println!("{l:>10} : {} valeurs, max {}", v.len(), v.iter().max().unwrap_or(&0));
        }
        println!("{:?}", t.elapsed());
    }

    use super::{auto_markers, expired, unclipped};

    #[test]
    fn auto_peaks() {
        // 10 min de fond à -40 dB, deux pics nets (100 s et 300 s) et un troisième trop proche du premier.
        let mut db = vec![-40.0f32; 6000];
        for (t, d) in [(1000, -5.0), (1050, -8.0), (3000, -6.0)] {
            db[t..t + 5].fill(d);
        }
        let got = auto_markers(&db);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!((got[0] - 100.0).abs() < 1.0 && (got[1] - 300.0).abs() < 1.0, "{got:?}");
        assert!(auto_markers(&vec![-90.0; 6000]).is_empty());
    }
    #[test]
    fn unclipped_markers() {
        assert_eq!(unclipped(&[5.0, 30.0, 100.0], &[(20.0, 29.5), (95.0, 120.0)]), 1);
        assert_eq!(unclipped(&[5.0], &[]), 1);
    }

    #[test]
    fn age() {
        let d = 86_400;
        assert!(!expired(0, 100 * d, 0)); // 0 = jamais
        assert!(!expired(10 * d, 23 * d, 14));
        assert!(expired(10 * d, 24 * d, 14));
        assert!(!expired(30 * d, 20 * d, 14)); // date dans le futur
    }
}

/// Corbeille : suppression, restauration, puis effacement après 30 jours.
#[cfg(test)]
#[test]
fn trash_roundtrip() {
    let dir = std::env::temp_dir().join(format!("clippy-trash-{}", std::process::id()));
    let cfg = Config { videos_dir: dir.to_string_lossy().into(), session_max_days: 0, ..Default::default() };
    let clip = cfg.clips_dir().join("a.webm");
    std::fs::write(&clip, b"x").unwrap();
    std::fs::write(side(&clip, "jpg"), b"j").unwrap();
    let t = trash(&cfg, &clip).unwrap();
    assert!(!clip.exists() && t.exists() && side(&t, "jpg").exists());
    assert_eq!(list_trash(&cfg).len(), 1);
    std::fs::write(&clip, b"y").unwrap(); // même nom revenu entre-temps : pas d'écrasement
    let back = restore(&cfg, &t).unwrap();
    assert_eq!(back.file_name().unwrap(), "a (2).webm");
    assert_eq!(read_meta(&back).deleted, 0);
    let t = trash(&cfg, &back).unwrap();
    let mut m = read_meta(&t);
    m.deleted = now() - 31 * 86_400;
    write_meta(&t, &m);
    cleanup(&cfg, None);
    assert!(!t.exists() && list_trash(&cfg).is_empty() && clip.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Essai sur une vraie session : CLIPPY_TEST_DIR contient Sessions/s.webm (cargo test -- --ignored).
#[cfg(test)]
#[test]
#[ignore]
fn real_exports() {
    let dir = std::env::var("CLIPPY_TEST_DIR").unwrap();
    let cfg = Config { videos_dir: dir.clone(), ..Default::default() };
    let s = PathBuf::from(&dir).join("Sessions").join("s.webm");
    let t = std::time::Instant::now();
    let _ = std::fs::remove_file(side(&s, "wave2"));
    let (peaks, auto) = waveform(&cfg, &s).unwrap();
    println!("wave {} valeurs, auto {auto:?}, {:?}", peaks.len(), t.elapsed());
    for (mode, tracks) in [("discord", None), ("gif", None), ("h264", Some(vec![(1, 1.0), (3, 0.25)]))] {
        let t = std::time::Instant::now();
        let end = if mode == "gif" { 66.0 } else { 300.0 };
        let out = export(&cfg, &[(s.clone(), 60.0, end)], None, mode, mode, tracks.as_deref(), "vodka").unwrap();
        println!("{mode}: {} octets, {:?}", std::fs::metadata(&out).unwrap().len(), t.elapsed());
    }
}
