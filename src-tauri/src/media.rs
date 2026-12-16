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
}

impl Default for Meta {
    fn default() -> Self {
        Meta { duration: 0.0, markers: vec![], game: String::new(), tracks: vec![], complete: true, favorite: false, clipped: vec![] }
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

/// Crée un clip dans le dossier Clips à partir de morceaux `(fichier, début, fin)` mis bout à bout
/// (concat de ffmpeg). `mode` : copy (instantané, toutes les pistes), h264 (compatible), av1 (léger).
/// `tracks` : pistes audio à mélanger (indices ≥ 1) ; None = piste 0 (tout).
pub fn export(cfg: &Config, parts: &[(PathBuf, f64, f64)], crop: Option<Crop>, mode: &str, name: &str, tracks: Option<&[usize]>, game: &str) -> Result<PathBuf, String> {
    let duration: f64 = parts.iter().map(|p| p.2 - p.1).sum();
    if parts.is_empty() || parts.iter().any(|p| p.2 <= p.1) {
        return Err("Sélection vide".into());
    }
    let src_ext = parts[0].0.extension().and_then(|e| e.to_str()).unwrap_or("webm").to_string();
    let ext = match mode {
        "copy" => src_ext.as_str(),
        "h264" => "mp4",
        _ => "webm",
    };
    let mut name = clean_name(name);
    if name.is_empty() {
        name = format!("Clip {}", crate::win::local_stamp());
    }
    let mut out = cfg.clips_dir().join(format!("{name}.{ext}"));
    for i in 2.. {
        if !out.exists() {
            break;
        }
        out = cfg.clips_dir().join(format!("{name} ({i}).{ext}"));
    }
    let list = std::env::temp_dir().join(format!("clippy-{}-{}.txt", std::process::id(), crate::win::local_stamp().replace(' ', "_")));
    let text: String = parts
        .iter()
        .map(|(f, s, e)| format!("file '{}'\ninpoint {s:.3}\noutpoint {e:.3}\n", f.display().to_string().replace('\'', "'\\''")))
        .collect();
    std::fs::write(&list, text).map_err(|e| e.to_string())?;
    let mut c = ffmpeg(cfg);
    if mode != "copy" {
        c.args(["-hwaccel", "auto"]);
    }
    c.args(["-f", "concat", "-safe", "0", "-i"]).arg(&list);
    let crop = crop.filter(|_| mode != "copy").map(|k| format!("crop={}:{}:{}:{}", k.w & !1, k.h & !1, k.x & !1, k.y & !1));
    if let Some(f) = &crop {
        c.args(["-vf", f]);
    }
    if mode == "copy" {
        c.args(["-map", "0", "-c", "copy", "-avoid_negative_ts", "make_zero"]);
    } else {
        c.args(["-map", "0:v:0"]);
        match tracks {
            None => drop(c.args(["-map", "0:a:0?"])),
            Some([]) => drop(c.arg("-an")),
            Some([one]) => drop(c.args(["-map", &format!("0:a:{one}")])),
            Some(many) => {
                let ins: String = many.iter().map(|t| format!("[0:a:{t}]")).collect();
                c.args(["-filter_complex", &format!("{ins}amix=inputs={}:normalize=0[mix]", many.len()), "-map", "[mix]"]);
            }
        }
    }
    let nvenc = cfg.encoder.contains("nvenc");
    match mode {
        "copy" => {}
        "h264" => {
            c.args(["-c:v", &cfg.encoder.replace("av1", "h264")]);
            if nvenc {
                c.args(["-preset", "p6", "-tune", "hq", "-rc", "vbr", "-cq", "21", "-b:v", "0"]);
            }
            c.args(["-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
        }
        _ => {
            c.args(["-c:v", &cfg.encoder]);
            if nvenc {
                c.args(["-preset", "p6", "-tune", "hq", "-rc", "vbr", "-cq", &cfg.quality.to_string(), "-b:v", "0"]);
            }
            c.args(["-c:a", "libopus", "-b:a", "160k"]);
        }
    }
    c.arg(&out);
    let res = run(c);
    let _ = std::fs::remove_file(&list);
    res?;
    let tracks = if mode == "copy" { read_meta(&parts[0].0).tracks } else { vec![] };
    write_meta(&out, &Meta { duration, game: game.to_string(), tracks, ..Default::default() });
    make_thumb(cfg, &out, duration);
    Ok(out)
}

/// Image PNG (sans perte) de la vidéo à `t` secondes, recadrée si besoin, dans le dossier Captures.
pub fn snapshot(cfg: &Config, src: &Path, t: f64, crop: Option<Crop>) -> Result<PathBuf, String> {
    let dir = PathBuf::from(&cfg.videos_dir).join("Captures");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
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
    let tmp = path.with_extension("repair.webm");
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

pub fn add_clipped(path: &Path, ranges: &[(f64, f64)]) {
    let mut m = read_meta(path);
    m.clipped.extend_from_slice(ranges);
    write_meta(path, &m);
}

pub fn set_markers(path: &Path, mut markers: Vec<f64>) {
    markers.retain(|m| m.is_finite() && *m >= 0.0);
    markers.sort_by(|a, b| a.total_cmp(b));
    let mut m = read_meta(path);
    m.markers = markers;
    write_meta(path, &m);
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
                markers: meta.markers,
                game: meta.game,
                tracks: meta.tracks,
                favorite: meta.favorite,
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

/// Plus vieux que `days` jours (0 = jamais) ?
fn expired(modified: u64, now: u64, days: u32) -> bool {
    days > 0 && now.saturating_sub(modified) >= days as u64 * 86_400
}

/// Nettoyage automatique (démarrage, fin de session) : sessions puis clips trop vieux, puis quota.
/// Les favoris et l'enregistrement en cours ne sont jamais touchés. Renvoie le nombre de fichiers supprimés.
pub fn cleanup(cfg: &Config, keep: Option<&Path>) -> usize {
    let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut n = 0;
    // Sessions : effacement définitif (comme le quota). Clips : corbeille, on peut encore les récupérer.
    for (dir, days, to_bin) in [(cfg.sessions_dir(), cfg.session_max_days, false), (cfg.clips_dir(), cfg.clip_max_days, true)] {
        for m in list_dir(&dir, keep) {
            if !m.favorite && !m.recording && keep != Some(m.path.as_path()) && expired(m.modified, now, days) {
                remove(&m.path, to_bin);
                n += 1;
            }
        }
    }
    n + enforce_quota(cfg, keep)
}

/// Supprime les sessions les plus anciennes au-delà de la limite (hors favoris). Les clips ne sont jamais touchés.
fn enforce_quota(cfg: &Config, keep: Option<&Path>) -> usize {
    let mut sessions = list_dir(&cfg.sessions_dir(), keep);
    let limit = (cfg.max_storage_gb * 1e9) as u64;
    let mut total: u64 = sessions.iter().map(|m| m.size).sum();
    let mut n = 0;
    while total > limit {
        let Some(old) = sessions.pop() else { break };
        if old.recording || old.favorite || keep == Some(old.path.as_path()) {
            continue;
        }
        total -= old.size;
        remove(&old.path, false);
        n += 1;
    }
    n
}

/// `to_bin` : corbeille (suppression manuelle) ; sinon effacement définitif (quota).
pub fn remove(path: &Path, to_bin: bool) {
    let mut sides = vec![side(path, "json"), side(path, "jpg")];
    sides.extend((0..8).map(|i| side(path, &format!("a{i}.webm"))));
    if to_bin {
        recycle(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
    sides.iter().for_each(|s| drop(std::fs::remove_file(s)));
}

fn recycle(path: &Path) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    let mut from: Vec<u16> = path.as_os_str().encode_wide_vec();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        ..Default::default()
    };
    unsafe {
        let _ = SHFileOperationW(&mut op);
    }
}

trait WideVec {
    fn encode_wide_vec(&self) -> Vec<u16>;
}
impl WideVec for std::ffi::OsStr {
    fn encode_wide_vec(&self) -> Vec<u16> {
        std::os::windows::ffi::OsStrExt::encode_wide(self).collect()
    }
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
    for s in ["json", "jpg"].into_iter().map(String::from).chain((0..8).map(|i| format!("a{i}.webm"))) {
        let _ = std::fs::rename(side(path, &s), side(&to, &s));
    }
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::{expired, unclipped};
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
