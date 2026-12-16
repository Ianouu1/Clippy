//! Fichiers vidéo : liste, métadonnées (.clippy/), vignettes, export (découpe/recadrage), quota.
use crate::config::Config;
use crate::recorder::NO_WINDOW;
use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

#[derive(Serialize, Deserialize, Default)]
pub struct Meta {
    pub duration: f64,
    pub markers: Vec<f64>,
    pub game: String,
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
    recording: bool,
}

#[derive(Deserialize)]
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

fn read_meta(path: &Path) -> Meta {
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

fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect::<String>().trim().to_string()
}

/// Découpe [start, end] de `src` dans le dossier Clips. `mode` : copy (instantané), h264 (compatible), av1 (léger).
pub fn export(cfg: &Config, src: &Path, start: f64, end: f64, crop: Option<Crop>, mode: &str, name: &str) -> Result<PathBuf, String> {
    if end <= start {
        return Err("Sélection vide".into());
    }
    let src_ext = src.extension().and_then(|e| e.to_str()).unwrap_or("webm");
    let ext = match mode {
        "copy" => src_ext,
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
    let mut c = ffmpeg(cfg);
    if mode != "copy" {
        c.args(["-hwaccel", "auto"]);
    }
    c.args(["-ss", &format!("{start:.3}")]).arg("-i").arg(src).args(["-t", &format!("{:.3}", end - start)]);
    let crop = crop.filter(|_| mode != "copy").map(|k| format!("crop={}:{}:{}:{}", k.w & !1, k.h & !1, k.x, k.y));
    if let Some(f) = &crop {
        c.args(["-vf", f]);
    }
    let nvenc = cfg.encoder.contains("nvenc");
    match mode {
        "copy" => drop(c.args(["-c", "copy", "-avoid_negative_ts", "make_zero"])),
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
    run({
        c.arg(&out);
        c
    })?;
    let src_meta = read_meta(src);
    let duration = end - start;
    write_meta(&out, &Meta { duration, markers: vec![], game: src_meta.game });
    make_thumb(cfg, &out, duration);
    Ok(out)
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
                markers: meta.markers,
                game: meta.game,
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

/// Supprime les sessions les plus anciennes au-delà de la limite. Les clips ne sont jamais touchés.
pub fn enforce_quota(cfg: &Config, keep: Option<&Path>) {
    let mut sessions = list_dir(&cfg.sessions_dir(), keep);
    let limit = (cfg.max_storage_gb * 1e9) as u64;
    let mut total: u64 = sessions.iter().map(|m| m.size).sum();
    while total > limit {
        let Some(old) = sessions.pop() else { break };
        if old.recording || keep == Some(old.path.as_path()) {
            continue;
        }
        total -= old.size;
        remove(&old.path, false);
    }
}

/// `to_bin` : corbeille (suppression manuelle) ; sinon effacement définitif (quota).
pub fn remove(path: &Path, to_bin: bool) {
    let sides = [side(path, "json"), side(path, "jpg")];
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
    for s in ["json", "jpg"] {
        let _ = std::fs::rename(side(path, s), side(&to, s));
    }
    Ok(to)
}

pub fn list_mics(cfg: &Config) -> Vec<String> {
    let out = Command::new(&cfg.ffmpeg)
        .args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"])
        .creation_flags(NO_WINDOW)
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_default();
    text.lines().filter(|l| l.ends_with("(audio)")).filter_map(|l| l.split('"').nth(1).map(String::from)).collect()
}
