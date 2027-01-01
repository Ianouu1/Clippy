//! Fichiers vidéo : liste, métadonnées (.clippy/), vignettes, export (découpe/recadrage), quota.
use crate::config::Config;
use crate::recorder::NO_WINDOW;
use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

/// Ce qui arrive au joueur, d'après le jeu.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Event {
    Kill,
    Death,
    Assist,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub duration: f64,
    pub markers: Vec<f64>,
    /// Notés par Clippy, à part des repères : ni comptés, ni à clipper.
    pub events: Vec<(f64, Event)>,
    pub game: String,
    /// Noms des pistes audio (vide = une seule piste).
    pub tracks: Vec<String>,
    /// false tant que l'enregistrement tourne : si on le retrouve ainsi au démarrage, il a été interrompu.
    pub complete: bool,
    /// Favori : jamais supprimé par le nettoyage automatique (âge ou quota).
    pub favorite: bool,
    /// Passages de la session déjà transformés en clips (début, fin), pour repérer les repères oubliés.
    pub clipped: Vec<(f64, f64)>,
    /// Date de mise dans « Supprimés récemment » (secondes Unix), 0 = pas supprimé.
    pub deleted: u64,
    /// Clip tiré d'une session : (date de fin de la session, début, fin dans la session), pour le ranger avec sa partie.
    pub from: Option<(u64, f64, f64)>,
    /// Durée lue dans la vidéo elle-même (sinon estimée, à vérifier au démarrage).
    pub probed: bool,
    /// Sortie de « Supprimés récemment » (secondes Unix) : le ménage compte son âge à partir de là.
    pub restored: u64,
    /// Réparation repoussée au prochain démarrage : pas la place d'une copie entière.
    pub no_room: bool,
    /// Adresse du clip en ligne (vide = pas en ligne).
    pub link: String,
}

impl Default for Meta {
    fn default() -> Self {
        Meta { duration: 0.0, markers: vec![], events: vec![], game: String::new(), tracks: vec![], complete: true, favorite: false, clipped: vec![], deleted: 0, from: None, probed: false, restored: 0, no_room: false, link: String::new() }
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
    events: Vec<(f64, Event)>,
    markers: Vec<f64>,
    pub game: String,
    tracks: Vec<String>,
    favorite: bool,
    recording: bool,
    /// Repères qu'aucun clip ne couvre.
    unclipped: usize,
    no_room: bool,
    clipped: Vec<(f64, f64)>,
    from: Option<(u64, f64, f64)>,
    deleted: u64,
    link: String,
    /// Âge pour le ménage : date de la vidéo ou, si elle est plus récente, de sa restauration.
    #[serde(skip)]
    since: u64,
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
    let _ = crate::config::write_atomic(&side(path, "json"), &serde_json::to_vec(m).unwrap_or_default());
}

/// Modifie la fiche d'une vidéo, une modification à la fois : sinon un favori posé pendant une autre écriture est perdu.
pub fn edit_meta(path: &Path, f: impl FnOnce(&mut Meta)) {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap();
    let mut m = read_meta(path);
    f(&mut m);
    write_meta(path, &m);
}

pub fn read_meta(path: &Path) -> Meta {
    let mut m: Meta = std::fs::read(side(path, "json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    m.game = crate::recorder::nice_name(m.game);
    m
}

pub fn ffmpeg(cfg: &Config) -> Command {
    let mut c = Command::new(&cfg.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y"]).stdin(Stdio::null()).stdout(Stdio::null()).creation_flags(NO_WINDOW);
    c
}

fn encoder_works(cfg: &Config, encoder: &str) -> bool {
    let mut c = ffmpeg(cfg);
    c.args(["-f", "lavfi", "-i", "color=s=256x256", "-frames:v", "1", "-pix_fmt", "yuv420p", "-c:v", encoder, "-f", "null", "-"]);
    run(c).is_ok()
}

/// Encodeurs des Réglages que ce PC sait faire tourner.
pub fn encoders(cfg: &Config) -> Vec<&'static str> {
    std::thread::scope(|s| {
        let tries = crate::config::ENCODERS.map(|e| (e, s.spawn(move || encoder_works(cfg, e))));
        tries.into_iter().filter_map(|(e, t)| t.join().unwrap_or(false).then_some(e)).collect()
    })
}

/// Encodeur d'export du même côté (NVIDIA, AMD, Intel ou processeur) que celui des Réglages.
fn same_side(cfg: &Config, codec: &str) -> String {
    match (cfg.encoder.rsplit_once('_'), codec) {
        (Some((_, side)), _) => format!("{codec}_{side}"),
        (None, "av1") if cfg.encoder == "libx264" => "libsvtav1".into(),
        (None, _) if cfg.encoder == "libx264" => "libx264".into(),
        _ => format!("{codec}_nvenc"),
    }
}

/// Premier encodeur de la liste qui marche vraiment sur ce PC (essai sur une image), retenu pour la suite.
fn pick_encoder(cfg: &Config, list: &[&str]) -> String {
    static SEEN: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(vec![]);
    let key = list.join(",");
    if let Some((_, e)) = SEEN.lock().unwrap().iter().find(|s| s.0 == key) {
        return e.clone();
    }
    let e = list.iter().find(|e| encoder_works(cfg, e)).unwrap_or(&list[list.len() - 1]).to_string();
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

/// Erreur d'un export annulé par l'utilisateur (l'interface la reconnaît).
pub const CANCELLED: &str = "Export annulé";

/// Comme `run`, en suivant l'avancement (`-progress pipe:1`) : `progress` reçoit les secondes écrites et rend false pour annuler.
fn run_progress(mut c: Command, progress: &dyn Fn(f64) -> bool) -> Result<(), String> {
    use std::io::{BufRead, Read};
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("ffmpeg introuvable : {e}"))?;
    let mut err = child.stderr.take().unwrap();
    let err = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = err.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    let mut t = 0.0;
    for l in std::io::BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        // « N/A » tant que rien n'est écrit : on garde la dernière valeur, l'annulation est vérifiée quand même.
        t = l.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()).map_or(t, |us| us.max(0.0) / 1e6);
        if !progress(t) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
    }
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    let err = err.join().unwrap_or_default();
    if ok { Ok(()) } else { Err(err.lines().last().unwrap_or("ffmpeg a échoué").to_string()) }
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

/// Limite d'envoi de Discord sans abonnement (20 Mo depuis août 2026), avec de la marge.
const DISCORD_BYTES: f64 = 19.5e6;

/// Souffle et ronflement du micro. Mesuré avec un souffle ajouté à -48 et -60 dB : 16 à 22 dB de moins, la voix garde son niveau.
const DENOISE: &str = "highpass=f=80,afftdn=nr=20:nf=-40,volume=2dB";

/// Piste `i` sans son bruit, pour l'écouter dans l'éditeur (≈ 50 s de calcul pour 3 h de partie, gardée ensuite).
pub fn clean_track(cfg: &Config, path: &Path, i: usize) -> Result<PathBuf, String> {
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let (out, tmp) = (side(path, "nr.webm"), side(path, "nr.tmp.webm"));
    if !out.exists() {
        let mut c = ffmpeg(cfg);
        c.arg("-i").arg(side(path, &format!("a{i}.webm"))).args(["-af", DENOISE, "-c:a", "libopus", "-b:a", "96k"]).arg(&tmp);
        c.creation_flags(NO_WINDOW | 0x4000);
        run(c).inspect_err(|_| drop(std::fs::remove_file(&tmp)))?;
        std::fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Crée un clip à partir de morceaux `(fichier, début, fin)` mis bout à bout (concat de ffmpeg).
/// `mode` : copy (instantané, toutes les pistes), h264 (compatible), av1 (léger),
/// discord (H.264 sous 20 Mo, dans un dossier temporaire hors de la liste, copié dans le presse-papiers),
/// gif (dans Captures, copié aussi).
/// `tracks` : pistes audio à mélanger `(indice ≥ 1, volume, sans bruit)` ; None = piste 0 (tout).
/// h264 et av1 gardent aussi chaque piste à part, telle qu'on l'entend dans le mélange (la piste 0).
/// `progress` : voir `run_progress`.
#[allow(clippy::too_many_arguments)]
pub fn export(cfg: &Config, parts: &[(PathBuf, f64, f64)], crop: Option<Crop>, mode: &str, name: &str, tracks: Option<&[(usize, f64, bool)]>, game: &str, progress: &dyn Fn(f64) -> bool) -> Result<PathBuf, String> {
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
    // Le fichier est créé tout de suite : deux exports lancés ensemble ne peuvent pas prendre le même nom.
    for i in 2.. {
        match std::fs::File::create_new(&out) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => out = dir.join(format!("{name} ({i}).{ext}")),
            Err(e) => return Err(e.to_string()),
            Ok(_) => break,
        }
    }
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let list = std::env::temp_dir().join(format!("clippy-{}-{}.txt", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let text: String = parts
        .iter()
        .map(|(f, s, e)| format!("file '{}'\ninpoint {s:.3}\noutpoint {e:.3}\n", f.display().to_string().replace('\'', "'\\''")))
        .collect();
    if let Err(e) = std::fs::write(&list, text) {
        let _ = std::fs::remove_file(&out);
        return Err(e.to_string());
    }
    let crop = crop.filter(|_| mode != "copy").map(|k| format!("crop={}:{}:{}:{}", k.w & !1, k.h & !1, k.x & !1, k.y & !1));
    let labels = read_meta(&parts[0].0).tracks;
    let stems = if matches!(mode, "gif" | "discord") { vec![] } else { stems(&labels, tracks) };
    let mut res = run_progress(encode(cfg, &list, &out, crop.as_deref(), mode, tracks, &stems, duration, 1.0), progress);
    if mode == "discord" && res.is_ok() {
        // Débit constant visé, mais l'encodeur peut déborder un peu : on refait une passe plus basse.
        let size = std::fs::metadata(&out).map(|m| m.len() as f64).unwrap_or(0.0);
        if size > DISCORD_BYTES {
            res = run(encode(cfg, &list, &out, crop.as_deref(), mode, tracks, &stems, duration, 0.95 * DISCORD_BYTES / size));
        }
    }
    let _ = std::fs::remove_file(&list);
    if res.is_err() {
        let _ = std::fs::remove_file(&out); // morceau de clip illisible
    }
    res?;
    if !matches!(mode, "gif" | "discord") {
        let tracks = match mode {
            "copy" => labels,
            _ if stems.is_empty() => vec![],
            _ => std::iter::once("Tout".to_string()).chain(stems.into_iter().map(|s| s.1)).collect(),
        };
        let real = probe_duration(cfg, &out);
        write_meta(&out, &Meta { duration: real.unwrap_or(duration), probed: real.is_some(), game: game.to_string(), tracks, ..Default::default() });
        make_thumb(cfg, &out, duration);
    }
    if matches!(mode, "discord" | "gif") {
        copy_file_to_clipboard(&out);
    }
    Ok(out)
}

/// Pistes gardées à part dans un clip réencodé : (indice dans la source, nom). Les pistes coupées et inutilisées n'y sont pas.
fn stems(labels: &[String], tracks: Option<&[(usize, f64, bool)]>) -> Vec<(usize, String)> {
    let name = |i: usize| labels.get(i).filter(|l| i > 0 && !l.is_empty()).cloned();
    match tracks {
        None => (1..labels.len()).filter_map(|i| Some((i, name(i)?))).collect(),
        // Nom différent du micro brut : l'éditeur ne lui repasse pas le filtre.
        Some(t) => t.iter().filter_map(|&(i, _, nr)| Some((i, if nr { format!("{} sans bruit", name(i)?) } else { name(i)? }))).collect(),
    }
}

#[allow(clippy::too_many_arguments)]
fn encode(cfg: &Config, list: &Path, out: &Path, crop: Option<&str>, mode: &str, tracks: Option<&[(usize, f64, bool)]>, stems: &[(usize, String)], duration: f64, factor: f64) -> Command {
    let mut c = ffmpeg(cfg);
    c.args(["-progress", "pipe:1"]);
    if mode != "copy" {
        c.args(["-hwaccel", "auto"]);
    }
    c.args(["-f", "concat", "-safe", "0", "-i"]).arg(list);
    let mut vf: Vec<String> = crop.map(String::from).into_iter().collect();
    // Discord : débit vidéo = ce qui reste de 19,5 Mo une fois l'audio (96 kb/s) compté.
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
            None => {
                c.args(["-map", "0:a:0?"]);
                for (i, _) in stems {
                    c.args(["-map", &format!("0:a:{i}")]);
                }
            }
            Some([]) => drop(c.arg("-an")),
            Some(list) => {
                let stem = |t: usize| stems.iter().any(|s| s.0 == t);
                let vols: String = list
                    .iter()
                    .enumerate()
                    .map(|(k, &(t, v, nr))| {
                        let clean = if nr { format!("{DENOISE},") } else { String::new() };
                        let split = if stem(t) { format!(",asplit[x{k}][s{t}]") } else { format!("[x{k}]") };
                        format!("[0:a:{t}]{clean}volume={v:.2}{split};")
                    })
                    .collect();
                let ins: String = (0..list.len()).map(|k| format!("[x{k}]")).collect();
                c.args(["-filter_complex", &format!("{vols}{ins}amix=inputs={}:normalize=0[mix]", list.len()), "-map", "[mix]"]);
                for (i, _) in stems {
                    c.args(["-map", &format!("[s{i}]")]);
                }
            }
        }
        if !stems.is_empty() {
            // Les lecteurs prennent la piste par défaut : le mélange.
            c.args(["-disposition:a", "0", "-disposition:a:0", "default"]);
            for (k, name) in std::iter::once("Tout").chain(stems.iter().map(|s| s.1.as_str())).enumerate() {
                // Le MP4 ne garde pas « title » : les logiciels de montage y lisent « handler_name ».
                for key in ["title", "handler_name"] {
                    c.args([format!("-metadata:s:a:{k}"), format!("{key}={name}")]);
                }
            }
        }
    }
    let h264 = pick_encoder(cfg, &[&same_side(cfg, "h264"), "h264_nvenc", "h264_amf", "h264_qsv", "libx264"]);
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
            let av1 = pick_encoder(cfg, &[&same_side(cfg, "av1"), "av1_nvenc", "av1_amf", "av1_qsv", "libsvtav1"]);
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
pub fn copy_file_to_clipboard(path: &Path) {
    set_clipboard("-LiteralPath", path.as_os_str());
}

pub fn copy_text_to_clipboard(text: &str) {
    set_clipboard("-Value", text.as_ref());
}

fn set_clipboard(kind: &str, what: &std::ffi::OsStr) {
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &format!("Set-Clipboard {kind} $env:CLIPPY_COPY")])
        .env("CLIPPY_COPY", what)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .status();
}

/// Copie d'un clip à mettre en ligne : même image, sans réencodage, et le mélange seul. Les pistes à part (micro, Discord)
/// et les informations du fichier restent sur le PC.
pub fn public_copy(cfg: &Config, path: &Path, out: &Path) -> Result<(), String> {
    let mut c = ffmpeg(cfg);
    c.arg("-i").arg(path).args(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", "-map_metadata", "-1", "-map_chapters", "-1", "-movflags", "+faststart"]).arg(out);
    run(c)
}

/// Copies à partager : dossier temporaire, vidé de ce qui a plus d'un jour.
pub fn share_dir() -> Result<PathBuf, String> {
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
/// (MP4 sous 20 Mo), sinon une copie réencodée hors de la liste des clips.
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
    export(cfg, &[(path.to_path_buf(), 0.0, meta.duration)], None, "discord", &name, None, &meta.game, &|_| true).map(drop)
}

fn captures_dir(cfg: &Config) -> Result<PathBuf, String> {
    let dir = PathBuf::from(&cfg.videos_dir).join("Captures");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn free_png(dir: &Path, base: &str) -> PathBuf {
    let names = std::iter::once(format!("{base}.png")).chain((2..).map(|i| format!("{base} ({i}).png")));
    names.map(|n| dir.join(n)).find(|p| !p.exists()).unwrap()
}

/// Capture d'écran PNG de `src` (entrée `ddagrab`) dans le dossier Captures.
pub fn grab(cfg: &Config, src: &str, game: &str) -> Result<PathBuf, String> {
    let out = free_png(&captures_dir(cfg)?, &format!("{game} {}", crate::win::local_stamp()));
    let mut c = ffmpeg(cfg);
    // La première image de ddagrab est toujours noire.
    c.args(["-f", "lavfi", "-i", src, "-frames:v", "1", "-vf", "trim=start_frame=1,hwdownload,format=bgra,format=rgb24"]).arg(&out);
    run(c)?;
    Ok(out)
}

/// Image PNG (sans perte) de la vidéo à `t` secondes, recadrée si besoin, dans le dossier Captures.
pub fn snapshot(cfg: &Config, src: &Path, t: f64, crop: Option<Crop>) -> Result<PathBuf, String> {
    let dir = captures_dir(cfg)?;
    let stem = src.file_stem().unwrap_or_default().to_string_lossy();
    let ms = (t.max(0.0) * 1000.0) as u64;
    let out = free_png(&dir, &format!("{stem} {}-{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000));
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

/// ffprobe est livré à côté de ffmpeg. Seul le nom du fichier change : le dossier s'appelle souvent « ffmpeg-… » lui aussi.
fn ffprobe_path(ffmpeg: &str) -> PathBuf {
    let p = Path::new(ffmpeg);
    p.with_file_name(p.file_name().unwrap_or_default().to_string_lossy().replace("ffmpeg", "ffprobe"))
}

fn ffprobe(cfg: &Config) -> Command {
    let mut c = Command::new(ffprobe_path(&cfg.ffmpeg));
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
/// Rend false si la vidéo est restée telle quelle.
pub fn repair(cfg: &Config, path: &Path) -> bool {
    repair_with(cfg, path, path.parent().and_then(crate::win::free_space))
}

fn repair_with(cfg: &Config, path: &Path, free: Option<u64>) -> bool {
    // Il faut la place d'une copie entière : sans elle, ffmpeg remplirait le disque et arrêterait la partie en cours.
    let need = path.metadata().map_or(0, |m| m.len()) + crate::recorder::FREE_STOP;
    let no_room = free.is_some_and(|b| b < need);
    edit_meta(path, |m| m.no_room = no_room);
    if no_room {
        return false;
    }
    let tmp = path.with_extension(format!("repair.{}", path.extension().and_then(|e| e.to_str()).unwrap_or("webm")));
    let mut c = ffmpeg(cfg);
    c.arg("-i").arg(path).args(["-map", "0", "-c", "copy"]).arg(&tmp);
    c.creation_flags(NO_WINDOW | 0x4000);
    if run(c).is_ok() && std::fs::rename(&tmp, path).is_ok() {
        // Pistes séparées écrites pendant la partie : coupées net elles aussi, refaites depuis la vidéo réparée.
        (0..8).for_each(|i| drop(std::fs::remove_file(side(path, &format!("a{i}.webm")))));
        let mut m = read_meta(path);
        let real = probe_duration(cfg, path);
        m.duration = real.unwrap_or(m.duration);
        m.probed = real.is_some();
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
        true
    } else {
        let _ = std::fs::remove_file(&tmp);
        false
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
    // Copie de réparation coupée net elle aussi : on recommence, mais seulement si l'originale est encore là.
    for m in list_dir(&cfg.sessions_dir(), None) {
        let orig = m.name.strip_suffix(".repair").map(|n| m.path.with_file_name(format!("{n}.{}", m.path.extension().unwrap_or_default().to_string_lossy())));
        if orig.is_some_and(|o| o.exists()) {
            let _ = remove(&m.path);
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

/// Durées jamais lues dans la vidéo (estimées par les anciennes versions, ou ffprobe absent) : relues une fois pour toutes.
pub fn fix_durations(cfg: &Config) -> usize {
    let mut n = 0;
    for m in list_dir(&cfg.sessions_dir(), None).into_iter().chain(list_dir(&cfg.clips_dir(), None)) {
        let meta = read_meta(&m.path);
        if meta.probed || !meta.complete {
            continue;
        }
        if let Some(d) = probe_duration(cfg, &m.path) {
            edit_meta(&m.path, |m| (m.duration, m.probed) = (d, true));
            n += 1;
        }
    }
    n
}

/// Niveau (0-255 = -60…0 dB) d'une moyenne des carrés d'échantillons entre -1 et 1.
pub fn level(mean_sq: f64) -> u8 {
    let d = 10.0 * mean_sq.max(1e-10).log10();
    ((d + 60.0).clamp(0.0, 60.0) / 60.0 * 255.0) as u8
}

/// Caches de l'onde : `.wave2` (piste 0) et `.tracks` (une onde par piste, vide pour la 0 et les inutilisées).
fn write_levels(path: &Path, mut lv: Vec<Vec<u8>>, labels: &[String]) {
    let _ = std::fs::write(side(path, "wave2"), lv.first().cloned().unwrap_or_default());
    if labels.len() > 1 {
        lv.resize(labels.len(), vec![]);
        lv[0].clear();
        lv.iter_mut().zip(labels).filter(|(_, l)| l.is_empty()).for_each(|(v, _)| v.clear());
        let _ = std::fs::write(side(path, "tracks"), serde_json::to_vec(&lv).unwrap_or_default());
    }
}

/// Fin d'enregistrement : niveaux mesurés pendant la partie, pistes séparées d'applis jamais attribuées effacées.
pub fn save_levels(path: &Path, lv: Vec<Vec<u8>>) {
    let labels = read_meta(path).tracks;
    for (i, l) in labels.iter().enumerate().skip(1) {
        if l.is_empty() {
            let _ = std::fs::remove_file(side(path, &format!("a{i}.webm")));
        }
    }
    write_levels(path, lv, &labels);
}

/// Onde de chaque piste et pistes séparées (copie sans réencodage), pour les vidéos qui ne les ont pas encore :
/// les sessions enregistrées depuis le 18/12/2026 les ont dès la fin de la partie.
fn prepare_audio(cfg: &Config, path: &Path) -> Result<(), String> {
    // Éditeur et vue Session demandent la même chose en même temps : un seul calcul, l'autre trouve le cache.
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let labels = read_meta(path).tracks;
    let multi = labels.len() > 1;
    let used: Vec<usize> = (0..labels.len().max(1)).filter(|&i| i == 0 || !labels[i].is_empty()).collect();
    let need = !side(path, "wave2").exists() || (multi && !side(path, "tracks").exists());
    let a = |i: usize| side(path, &format!("a{i}.webm"));
    // Une seule lecture de la vidéo, sans décodage ; la piste 0 seulement le temps de calculer son onde.
    let copies: Vec<usize> = if multi { used.iter().copied().filter(|&i| (i > 0 || need) && !a(i).exists()).collect() } else { vec![] };
    if !copies.is_empty() {
        let tmp = |i: usize| side(path, &format!("a{i}.tmp.webm"));
        let mut c = ffmpeg(cfg);
        c.arg("-i").arg(path);
        // Un clip MP4 est en AAC, que le WebM refuse.
        let codec = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) { "libopus" } else { "copy" };
        for &i in &copies {
            c.args(["-map", &format!("0:a:{i}"), "-c", codec]).arg(tmp(i));
        }
        let ok = run(c).is_ok();
        for &i in &copies {
            if !(ok && std::fs::rename(tmp(i), a(i)).is_ok()) {
                let _ = std::fs::remove_file(tmp(i));
            }
        }
    }
    if !need {
        return Ok(());
    }
    // Le décodage Opus fait tout le temps (~40 s par piste pour 3 h de partie) : une piste par cœur.
    let lv: Vec<Vec<u8>> = std::thread::scope(|sc| {
        let jobs: Vec<_> = used.iter().map(|&i| sc.spawn(move || levels_of(cfg, &if multi { a(i) } else { path.to_path_buf() }))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_default()).collect()
    });
    if multi {
        let _ = std::fs::remove_file(a(0));
    }
    if lv[0].is_empty() {
        return Err("Pas de son".into());
    }
    let mut all = vec![vec![]; labels.len().max(1)];
    for (v, &i) in lv.into_iter().zip(&used) {
        all[i] = v;
    }
    write_levels(path, all, &labels);
    Ok(())
}

/// Niveau par dixième de seconde de la première piste audio d'un fichier (vide si illisible).
fn levels_of(cfg: &Config, src: &Path) -> Vec<u8> {
    use std::io::Read;
    const BUCKET: usize = 400; // à 4 kHz
    let mut c = ffmpeg(cfg);
    // Rééchantillonnage le plus simple : seul le niveau compte, et il ne coûte alors plus rien.
    c.arg("-i").arg(src).args(["-map", "0:a:0", "-af", "aresample=4000:filter_size=1:phase_shift=0", "-ac", "1", "-f", "s16le", "-"]);
    let Ok(mut child) = c.stdout(Stdio::piped()).spawn() else { return vec![] };
    let (mut out, mut e, mut n) = (vec![], 0f64, 0usize);
    let (mut buf, mut odd) = (vec![0u8; 64 * 1024], None);
    if let Some(mut pipe) = child.stdout.take() {
        while let Ok(got @ 1..) = pipe.read(&mut buf) {
            for &b in &buf[..got] {
                let Some(lo) = odd.take() else { odd = Some(b); continue };
                let x = i16::from_le_bytes([lo, b]) as f64 / 32768.0;
                e += x * x;
                n += 1;
                if n == BUCKET {
                    out.push(level(e / BUCKET as f64));
                    (e, n) = (0.0, 0);
                }
            }
        }
    }
    let _ = child.wait();
    out
}

/// Pistes audio séparées pour l'aperçu de l'éditeur.
/// Une entrée par piste du fichier ; None pour une piste d'appli jamais attribuée (silence).
pub fn extract_tracks(cfg: &Config, path: &Path) -> Vec<(String, Option<PathBuf>)> {
    let labels = read_meta(path).tracks;
    if labels.len() <= 1 {
        return vec![];
    }
    let _ = prepare_audio(cfg, path);
    labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| {
            let p = side(path, &format!("a{i}.webm"));
            let ok = i > 0 && !label.is_empty() && p.exists();
            (label, ok.then_some(p))
        })
        .collect()
}

pub fn set_favorite(path: &Path, on: bool) {
    edit_meta(path, |m| m.favorite = on);
}

/// Nombre de repères hors de tout passage clippé (une seconde de marge de chaque côté).
fn unclipped(markers: &[f64], clipped: &[(f64, f64)]) -> usize {
    markers.iter().filter(|&&t| !clipped.iter().any(|&(s, e)| t >= s - 1.0 && t <= e + 1.0)).count()
}

/// Clip demandé en jeu mais raté (disque plein, ffmpeg absent) : son passage n'est plus noté comme clippé,
/// et un repère garde le moment, à clipper plus tard.
pub fn clip_failed(path: &Path, start: f64, at: f64) {
    edit_meta(path, |m| {
        m.clipped.retain(|c| c.0 != start);
        m.markers = clean_times([m.markers.clone(), vec![at]].concat());
    });
}

pub fn set_from(path: &Path, from: (u64, f64, f64)) {
    edit_meta(path, |m| m.from = Some(from));
}

pub fn add_clipped(path: &Path, ranges: &[(f64, f64)]) {
    edit_meta(path, |m| m.clipped.extend_from_slice(ranges));
}

fn clean_times(mut v: Vec<f64>) -> Vec<f64> {
    v.retain(|m| m.is_finite() && *m >= 0.0);
    v.sort_by(|a, b| a.total_cmp(b));
    v
}

pub fn set_markers(path: &Path, markers: Vec<f64>) {
    edit_meta(path, |m| m.markers = clean_times(markers));
}

/// Forme d'onde de la piste « Tout » : 0-255 = -60…0 dB par dixième de seconde.
pub fn waveform(cfg: &Config, path: &Path) -> Result<Vec<u8>, String> {
    prepare_audio(cfg, path)?;
    std::fs::read(side(path, "wave2")).map_err(|e| e.to_string())
}

/// Forme d'onde de chaque piste (même échelle que `waveform`), indexée comme `Meta.tracks` ;
/// vide pour la piste 0 (déjà dans `waveform`) et les emplacements inutilisés.
pub fn track_waves(cfg: &Config, path: &Path) -> Result<Vec<Vec<u8>>, String> {
    let labels = read_meta(path).tracks;
    if labels.len() <= 1 {
        return Ok(vec![vec![]; labels.len()]);
    }
    prepare_audio(cfg, path)?;
    std::fs::read(side(path, "tracks")).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| "Pas de son".into())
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
            let modified = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some(Media {
                name: path.file_stem()?.to_string_lossy().into(),
                size: md.len(),
                modified,
                since: modified.max(meta.restored),
                duration: meta.duration,
                thumb,
                unclipped: unclipped(&meta.markers, &meta.clipped),
                no_room: meta.no_room,
                clipped: meta.clipped,
                from: meta.from,
                markers: meta.markers,
                events: meta.events,
                game: meta.game,
                tracks: meta.tracks,
                favorite: meta.favorite,
                deleted: meta.deleted,
                link: meta.link,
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
    edit_meta(&to, |m| m.deleted = now());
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
    edit_meta(&to, |m| (m.deleted, m.restored) = (0, now()));
    Ok(to)
}

/// Plus vieux que `days` jours (0 = jamais) ?
fn expired(modified: u64, now: u64, days: u32) -> bool {
    days > 0 && now.saturating_sub(modified) >= days as u64 * 86_400
}

/// Nettoyage automatique (démarrage, fin de session) : sessions puis clips trop vieux, puis quota.
/// Les favoris et l'enregistrement en cours ne sont jamais touchés. Renvoie le nombre de fichiers supprimés.
pub fn cleanup(cfg: &Config, keep: &[PathBuf]) -> usize {
    let now = now();
    let mut n = 0;
    // Sessions : effacement définitif (comme le quota). Clips : « Supprimés récemment », on peut encore les récupérer.
    for (dir, days, to_trash) in [(cfg.sessions_dir(), cfg.session_max_days, false), (cfg.clips_dir(), cfg.clip_max_days, true)] {
        for m in list_dir(&dir, None) {
            if !m.favorite && !keep.contains(&m.path) && expired(m.since, now, days) {
                let gone = if to_trash { trash(cfg, &m.path).is_ok() } else { remove(&m.path).is_ok() };
                n += gone as usize;
            }
        }
    }
    // Supprimés depuis plus de 30 jours : effacés pour de bon (sans date connue : gardés).
    for m in list_trash(cfg) {
        if m.deleted > 0 && expired(m.deleted, now, TRASH_DAYS) {
            n += remove(&m.path).is_ok() as usize;
        }
    }
    n + enforce_quota(cfg, keep)
}

/// Au-delà de la limite, efface d'abord les sessions de « Supprimés récemment » (les plus anciennement supprimées),
/// puis les sessions les plus anciennes (hors favoris). Les clips ne sont jamais touchés.
fn enforce_quota(cfg: &Config, keep: &[PathBuf]) -> usize {
    let mut sessions = list_dir(&cfg.sessions_dir(), None);
    sessions.sort_by(|a, b| b.since.cmp(&a.since)); // pop() = la plus ancienne
    let mut trashed = list_dir(&cfg.trash_dir().join("Sessions"), None);
    trashed.sort_by(|a, b| b.deleted.cmp(&a.deleted)); // pop() = la plus anciennement supprimée
    let limit = (cfg.max_storage_gb * 1e9) as u64;
    let mut total: u64 = sessions.iter().chain(&trashed).map(|m| m.size).sum();
    let mut n = 0;
    while total > limit {
        let Some(old) = trashed.pop().or_else(|| sessions.pop()) else { break };
        if (old.favorite && old.deleted == 0) || keep.contains(&old.path) {
            continue;
        }
        // Ouverte ailleurs : elle partira la prochaine fois, aucune plus récente n'est effacée à sa place.
        total -= old.size;
        n += remove(&old.path).is_ok() as usize;
    }
    n
}

fn side_exts() -> impl Iterator<Item = String> {
    ["json", "jpg", "wave", "wave2", "tracks", "nr.webm"].into_iter().map(String::from).chain((0..8).map(|i| format!("a{i}.webm")))
}

/// Effacement définitif de la vidéo et de ses fichiers annexes. Vidéo ouverte ailleurs (VLC…) : rien n'est effacé,
/// sinon elle resterait sans ses repères ni son favori.
pub fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => side_exts().for_each(|e| drop(std::fs::remove_file(side(path, &e)))),
    }
    Ok(())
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
    fn open_video_keeps_its_markers() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("clippy-open-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ..Default::default() };
        let v = cfg.sessions_dir().join("GTA.webm");
        std::fs::write(&v, b"x").unwrap();
        write_meta(&v, &Meta { markers: vec![5.0], ..Default::default() });
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&v).unwrap(); // comme un lecteur vidéo
        assert!(remove(&v).is_err());
        assert_eq!(read_meta(&v).markers, vec![5.0]);
        drop(held);
        remove(&v).unwrap();
        assert!(!v.exists() && read_meta(&v).markers.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Quota dépassé et plus vieille session ouverte ailleurs : la plus récente n'est pas effacée à sa place.
    #[test]
    fn quota_spares_newer_when_oldest_is_open() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("clippy-quota-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), max_storage_gb: 15e-9, session_max_days: 0, ..Default::default() };
        let (old, new) = (cfg.sessions_dir().join("a.webm"), cfg.sessions_dir().join("b.webm"));
        for p in [&old, &new] { std::fs::write(p, [0; 10]).unwrap(); }
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(999)).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&old).unwrap();
        assert_eq!(cleanup(&cfg, &[]), 0);
        assert!(old.exists() && new.exists());
        drop(held);
        assert_eq!(cleanup(&cfg, &[]), 1);
        assert!(!old.exists() && new.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Réparation impossible (ici sans ffmpeg) : rien n'est perdu et la session reste à réparer.
    #[test]
    fn failed_repair_loses_nothing() {
        let root = std::env::temp_dir().join(format!("clippy-repair-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ffmpeg: "absent".into(), ..Default::default() };
        let [cut, copy, alone] = ["GTA.webm", "GTA.repair.webm", "Ace.repair.webm"].map(|n| cfg.sessions_dir().join(n));
        for p in [&cut, &copy, &alone] { std::fs::write(p, b"x").unwrap(); }
        write_meta(&cut, &Meta { complete: false, markers: vec![5.0], game: "GTA".into(), ..Default::default() });
        repair_all(&cfg);
        assert!(!copy.exists(), "copie coupée net : l'originale est là");
        assert!(alone.exists(), "sans originale, c'est la seule qui reste");
        assert_eq!(std::fs::read(&cut).unwrap(), b"x");
        let m = read_meta(&cut);
        assert!(!m.complete && m.markers == vec![5.0]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Pas la place d'une copie : la vidéo reste telle quelle et la carte le dit, jusqu'à l'essai suivant.
    #[test]
    fn postponed_repair_is_shown() {
        let root = std::env::temp_dir().join(format!("clippy-place-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ffmpeg: "absent".into(), ..Default::default() };
        let v = cfg.sessions_dir().join("GTA.webm");
        std::fs::write(&v, b"x").unwrap();
        write_meta(&v, &Meta { complete: false, markers: vec![5.0], ..Default::default() });
        let shown = || list_dir(&cfg.sessions_dir(), None)[0].no_room;
        assert!(!repair_with(&cfg, &v, Some(crate::recorder::FREE_STOP)) && shown());
        assert!(std::fs::read(&v).unwrap() == b"x" && read_meta(&v).markers == vec![5.0]);
        assert!(!repair_with(&cfg, &v, Some(crate::recorder::FREE_STOP + 1)) && !shown(), "assez de place : l'échec vient d'ailleurs");
        let _ = std::fs::remove_dir_all(&root);
    }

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

    #[test]
    fn export_follows_encoder_choice() {
        let side = |e: &str, codec| same_side(&Config { encoder: e.into(), ..Default::default() }, codec);
        assert_eq!([side("vp9_qsv", "h264"), side("h264_amf", "av1")], ["h264_qsv", "av1_amf"]);
        assert_eq!([side("libx264", "h264"), side("libx264", "av1"), side("auto", "av1")], ["libx264", "libsvtav1", "av1_nvenc"]);
    }

    #[test]
    fn ffprobe_next_to_ffmpeg() {
        assert_eq!(ffprobe_path(r"C:\ffmpeg-9.1\bin\ffmpeg.exe"), Path::new(r"C:\ffmpeg-9.1\bin\ffprobe.exe"));
        assert_eq!(ffprobe_path("ffmpeg"), Path::new("ffprobe"));
    }

    /// Une vieille session restaurée survit au ménage ; une fiche modifiée garde le reste.
    #[test]
    fn restored_session_is_kept() {
        let root = std::env::temp_dir().join(format!("clippy-restore-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), session_max_days: 14, ..Default::default() };
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(20 * 86_400);
        let [a, b] = ["a.webm", "b.webm"].map(|n| {
            let p = cfg.sessions_dir().join(n);
            std::fs::write(&p, b"x").unwrap();
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap();
            p
        });
        set_markers(&a, vec![3.0]);
        let a = restore(&cfg, &trash(&cfg, &a).unwrap()).unwrap();
        cleanup(&cfg, &[]);
        assert!(a.exists() && !b.exists());
        assert_eq!(read_meta(&a).markers, vec![3.0]);
        assert!(!std::fs::read_dir(cfg.sessions_dir().join(".clippy")).unwrap().flatten().any(|e| e.path().extension().is_some_and(|x| x == "tmp")));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Deux exports lancés ensemble, et la durée d'une session coupée net : `cargo test exports_together -- --ignored` (demande ffmpeg).
    #[test]
    #[ignore]
    fn exports_together() {
        let root = std::env::temp_dir().join(format!("clippy-pair-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ffmpeg: Config::load().ffmpeg, ..Default::default() };
        let src = cfg.sessions_dir().join("s.webm");
        let mut c = ffmpeg(&cfg);
        c.args(["-f", "lavfi", "-i", "testsrc=s=320x180:d=40", "-c:v", "libvpx", "-g", "15"]).arg(&src);
        run(c).unwrap();
        write_meta(&src, &Meta { complete: false, game: "j".into(), ..Default::default() });
        repair_all(&cfg);
        assert!((read_meta(&src).duration - 40.0).abs() < 0.5);
        for _ in 0..8 {
            let one = |a, b| export(&cfg, &[(src.clone(), a, b)], None, "copy", "clip", None, "j", &|_| true).unwrap();
            let (a, b) = std::thread::scope(|s| {
                let (a, b) = (s.spawn(|| one(0.0, 5.0)), s.spawn(|| one(20.0, 32.0)));
                (a.join().unwrap(), b.join().unwrap())
            });
            assert!(a != b && read_meta(&a).duration < 8.0 && read_meta(&b).duration > 11.0);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Capture de l'écran principal, pas noire : `cargo test screen_grab -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn screen_grab() {
        let root = std::env::temp_dir().join(format!("clippy-capture-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ffmpeg: Config::load().ffmpeg, ..Default::default() };
        let t = std::time::Instant::now();
        let png = grab(&cfg, "ddagrab=output_idx=0:framerate=30:draw_mouse=0:offset_x=100:offset_y=80:video_size=800x600", "essai").unwrap();
        let took = t.elapsed();
        let px = Command::new(&cfg.ffmpeg).args(["-v", "error", "-i"]).arg(&png).args(["-pix_fmt", "gray", "-f", "rawvideo", "-"]).output().unwrap().stdout;
        let _ = std::fs::remove_dir_all(&root);
        println!("{took:?}, luminosité {}", px.iter().map(|&p| p as u64).sum::<u64>() / px.len() as u64);
        assert!(px.len() == 800 * 600 && px.iter().any(|&p| p > 40));
    }

    /// Un clip réencodé garde ses pistes à part, et l'éditeur les relit : `cargo test clip_keeps_tracks -- --ignored` (demande ffmpeg).
    #[test]
    #[ignore]
    fn clip_keeps_tracks() {
        let root = std::env::temp_dir().join(format!("clippy-pistes-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ffmpeg: Config::load().ffmpeg, ..Default::default() };
        let src = cfg.sessions_dir().join("s.webm");
        let mut c = ffmpeg(&cfg);
        c.args(["-f", "lavfi", "-i", "testsrc=s=320x180:d=6", "-f", "lavfi", "-i", "sine=f=300:r=48000:d=6", "-f", "lavfi", "-i", "sine=f=900:r=48000:d=6"]);
        c.args(["-f", "lavfi", "-i", "anullsrc=r=48000:d=6", "-filter_complex", "[1:a][2:a]amix=normalize=0[m]"]);
        // Tout, Jeu, (vide), Micro
        c.args(["-map", "0:v", "-map", "[m]", "-map", "1:a", "-map", "3:a", "-map", "2:a", "-c:v", "libvpx", "-g", "15", "-c:a", "libopus"]).arg(&src);
        run(c).unwrap();
        write_meta(&src, &Meta { duration: 6.0, tracks: ["Tout", "Jeu", "", "Micro"].map(String::from).to_vec(), ..Default::default() });
        let make = |src: &Path, mode: &str, t: Option<&[(usize, f64, bool)]>| {
            let out = export(&cfg, &[(src.to_path_buf(), 1.0, 5.0)], None, mode, "x", t, "j", &|_| true).unwrap();
            let labels = read_meta(&out).tracks;
            if mode != "discord" {
                assert_eq!(audio_track_count(&cfg, &out), labels.len(), "{mode}");
            }
            (out, labels)
        };
        for mode in ["h264", "av1"] {
            let (out, labels) = make(&src, mode, None);
            assert_eq!(labels, ["Tout", "Jeu", "Micro"]);
            assert!(extract_tracks(&cfg, &out).iter().skip(1).all(|t| t.1.is_some()));
            let w = track_waves(&cfg, &out).unwrap();
            assert!(w[1..].iter().all(|v| v.len() >= 38 && v[20] > 100), "{mode} {w:?}");
        }
        // Volume et filtre sont dans la piste ; une piste coupée n'est pas dans le clip.
        let (out, labels) = make(&src, "h264", Some(&[(1, 0.1, false), (3, 1.0, true)]));
        assert_eq!(labels, ["Tout", "Jeu", "Micro sans bruit"]);
        assert!(track_waves(&cfg, &out).unwrap()[1][20] + 60 < track_waves(&cfg, &src).unwrap()[1][20]);
        assert_eq!(make(&src, "h264", Some(&[(3, 1.0, false)])).1, ["Tout", "Micro"]);
        assert_eq!(make(&src, "h264", Some(&[])).1.len(), 0);
        // Un clip tiré d'un clip, et Discord : une seule piste.
        assert_eq!(make(&out, "h264", None).1, ["Tout", "Jeu", "Micro sans bruit"]);
        assert_eq!(audio_track_count(&cfg, &make(&src, "discord", None).0), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Souffle sur la piste micro, à l'écoute et à l'export : `cargo test denoise -- --ignored --nocapture` (demande ffmpeg).
    #[test]
    #[ignore]
    fn denoise() {
        let root = std::env::temp_dir().join(format!("clippy-bruit-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), ffmpeg: Config::load().ffmpeg, ..Default::default() };
        let src = cfg.sessions_dir().join("s.webm");
        let mut c = ffmpeg(&cfg);
        c.args(["-f", "lavfi", "-i", "testsrc=s=320x180:d=12", "-f", "lavfi", "-i", "anoisesrc=c=pink:r=48000:a=0.02:d=12"]);
        c.args(["-map", "0:v", "-map", "1:a", "-map", "1:a", "-c:v", "libvpx", "-g", "15", "-c:a", "libopus"]).arg(&src);
        run(c).unwrap();
        write_meta(&src, &Meta { duration: 12.0, tracks: vec!["Tout".into(), "Micro".into()], ..Default::default() });
        extract_tracks(&cfg, &src);
        let mean = |p: &Path| levels_of(&cfg, p).iter().skip(30).map(|&v| v as f64).sum::<f64>() / 80.0 * 60.0 / 255.0 - 60.0;
        let mix = |nr| export(&cfg, &[(src.clone(), 0.0, 12.0)], None, "h264", "x", Some(&[(1, 1.0, nr)]), "j", &|_| true).unwrap();
        let (raw, heard, plain, clean) = (mean(&side(&src, "a1.webm")), mean(&clean_track(&cfg, &src, 1).unwrap()), mean(&mix(false)), mean(&mix(true)));
        println!("piste {raw:.1} dB, écoute {heard:.1}, export {plain:.1}, export sans bruit {clean:.1}");
        let _ = std::fs::remove_dir_all(&root);
        assert!(heard < raw - 8.0 && clean < plain - 8.0);
    }

    use super::{expired, level, unclipped};

    #[test]
    fn levels() {
        assert_eq!(level(1.0), 255);
        assert_eq!(level(0.0), 0);
        assert_eq!(level(1e-3), 127); // -30 dB : mi-hauteur
    }
    #[test]
    fn failed_clip_leaves_a_marker() {
        let root = std::env::temp_dir().join(format!("clippy-raté-{}", std::process::id()));
        let v = root.join("GTA.webm");
        write_meta(&v, &Meta { markers: vec![5.0, 90.0], clipped: vec![(10.0, 40.0), (60.0, 80.0)], ..Default::default() });
        clip_failed(&v, 10.0, 35.0);
        let m = read_meta(&v);
        assert_eq!((m.markers, m.clipped), (vec![5.0, 35.0, 90.0], vec![(60.0, 80.0)]));
        let _ = std::fs::remove_dir_all(&root);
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
    cleanup(&cfg, &[]);
    assert!(!t.exists() && list_trash(&cfg).is_empty() && clip.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Export suivi puis annulé en route, avec une vidéo de synthèse : cargo test export_progress -- --ignored (demande ffmpeg).
#[cfg(test)]
#[test]
#[ignore]
fn export_progress() {
    let dir = std::env::temp_dir().join("clippy-test-export");
    let _ = std::fs::remove_dir_all(&dir);
    let ffmpeg = Config::load().ffmpeg;
    let cfg = Config { videos_dir: dir.display().to_string(), ffmpeg, ..Default::default() };
    std::fs::create_dir_all(cfg.clips_dir().join(".clippy")).unwrap();
    let src = dir.join("s.mkv");
    let mut c = super::media::ffmpeg(&cfg);
    c.args(["-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=60:d=60", "-c:v", "libx264", "-preset", "ultrafast"]).arg(&src);
    run(c).unwrap();
    let seen = std::cell::RefCell::new(vec![]);
    let go = |stop: f64| export(&cfg, &[(src.clone(), 0.0, 60.0)], None, "h264", "essai", None, "jeu", &|t| { seen.borrow_mut().push(t); t < stop });
    assert_eq!(go(5.0).unwrap_err(), CANCELLED);
    assert!(!cfg.clips_dir().join("essai.mp4").exists());
    seen.borrow_mut().clear();
    assert!(go(f64::MAX).unwrap().exists());
    let s = seen.borrow();
    assert!(s.windows(2).all(|w| w[0] <= w[1]) && *s.last().unwrap() > 59.0, "{s:?}");
    drop(s);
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
    let peaks = waveform(&cfg, &s).unwrap();
    println!("wave {} valeurs, {:?}", peaks.len(), t.elapsed());
    for (mode, tracks) in [("discord", None), ("gif", None), ("h264", Some(vec![(1, 1.0, false), (3, 0.25, true)]))] {
        let t = std::time::Instant::now();
        let end = if mode == "gif" { 66.0 } else { 300.0 };
        let out = export(&cfg, &[(s.clone(), 60.0, end)], None, mode, mode, tracks.as_deref(), "vodka", &|_| true).unwrap();
        println!("{mode}: {} octets, {:?}", std::fs::metadata(&out).unwrap().len(), t.elapsed());
    }
}
