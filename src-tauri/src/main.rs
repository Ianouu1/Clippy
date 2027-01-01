#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod auto;
mod config;
mod covers;
mod gta;
mod link;
mod media;
mod menu;
mod overlay;
mod recorder;
mod valorant;
mod win;

use config::Config;
use recorder::{Shared, Status};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{include_image, AppHandle, Emitter, Listener, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};

type Sh<'a> = State<'a, Arc<Shared>>;

// « command(async) » : la commande tourne hors du fil de la fenêtre. Sinon un disque lent ou le verrou de `rec`
// (tenu plusieurs secondes pendant qu'un enregistrement démarre) gèle l'interface.

/// Les commandes ne touchent qu'aux fichiers du dossier vidéos.
fn owned(sh: &Shared, path: &Path) -> Result<PathBuf, String> {
    let root = std::fs::canonicalize(&sh.cfg().videos_dir).map_err(|e| e.to_string())?;
    let p = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !p.starts_with(&root) {
        return Err("Fichier hors du dossier Clippy".into());
    }
    if sh.recording_path().is_some_and(|r| std::fs::canonicalize(r).ok() == Some(p.clone())) {
        return Err("Enregistrement en cours".into());
    }
    Ok(path.to_path_buf())
}

#[derive(serde::Serialize)]
struct MediaLists {
    sessions: Vec<media::Media>,
    clips: Vec<media::Media>,
    trash: Vec<media::Media>,
    /// Jaquette de chaque jeu qui en a une.
    covers: std::collections::HashMap<String, PathBuf>,
}

#[tauri::command(async)]
fn list_media(sh: Sh) -> MediaLists {
    let cfg = sh.cfg();
    let (sessions, clips) = media::list(&cfg, sh.recording_path().as_deref());
    let covers = covers::find(&cfg, sessions.iter().chain(&clips).map(|m| m.game.as_str()));
    MediaLists { sessions, clips, trash: media::list_trash(&cfg), covers }
}

#[tauri::command(async)]
fn status(sh: Sh) -> Status {
    sh.status()
}

/// La fenêtre de Clippy est-elle cachée ? (l'éditeur se met alors en pause)
#[tauri::command(async)]
fn covered(app: AppHandle) -> bool {
    app.get_webview_window("main").and_then(|w| w.hwnd().ok()).is_some_and(|h| win::covered(h.0 as isize))
}

#[tauri::command(async)]
fn list_sources() -> (Vec<win::Screen>, Vec<win::Window>) {
    (win::screens(), win::windows())
}

/// Aperçu en direct d'une source (BMP brut, rafraîchi par l'interface chaque seconde).
#[tauri::command]
async fn source_thumb(kind: String, id: i64) -> Result<tauri::ipc::Response, String> {
    let shot = match kind.as_str() {
        "screen" => win::screens().into_iter().find(|s| s.idx as i64 == id).and_then(|s| win::thumbnail(0, s.rect, 320)),
        _ => win::thumbnail(id as isize, Default::default(), 320),
    };
    shot.map(tauri::ipc::Response::new).ok_or_else(|| "Aperçu indisponible".into())
}

#[tauri::command(async)]
fn record_source(app: AppHandle, sh: Sh, kind: String, id: i64) -> Result<Status, String> {
    recorder::record_source(&app, &sh, &kind, id)
}

#[tauri::command]
async fn share_discord(sh: Sh<'_>, path: PathBuf) -> Result<(), String> {
    let (path, cfg) = (owned(&sh, &path)?, sh.cfg());
    tauri::async_runtime::spawn_blocking(move || media::share_discord(&cfg, &path)).await.map_err(|e| e.to_string())?
}

/// Met le clip en ligne (ou reprend son lien) et copie l'adresse.
#[tauri::command]
async fn share_link(app: AppHandle, sh: Sh<'_>, path: PathBuf) -> Result<String, String> {
    let (path, cfg) = (owned(&sh, &path)?, sh.cfg());
    tauri::async_runtime::spawn_blocking(move || link::share(&cfg, &path, &|p| drop(app.emit_to("main", "link-progress", (&path, p))))).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn unshare_link(sh: Sh<'_>, path: PathBuf) -> Result<(), String> {
    let (path, cfg) = (owned(&sh, &path)?, sh.cfg());
    tauri::async_runtime::spawn_blocking(move || link::unshare(&cfg, &path)).await.map_err(|e| e.to_string())?
}

/// Retour affiché par les boutons du bandeau « Clip prêt ».
#[tauri::command]
fn overlay_note(app: AppHandle, kind: String, title: String, sub: String) {
    overlay::note(&app, &kind, &title, &sub);
}

/// Clip à ouvrir dans l'éditeur, demandé depuis le bandeau (la fenêtre le prend au chargement ou sur « open-clip »).
static OPEN: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

#[tauri::command]
fn open_clip(app: AppHandle, sh: Sh, path: PathBuf) -> Result<(), String> {
    *OPEN.lock().unwrap() = Some(owned(&sh, &path)?);
    open_window(&app);
    let _ = app.emit_to("main", "open-clip", ());
    Ok(())
}

#[tauri::command]
fn take_open() -> Option<PathBuf> {
    OPEN.lock().unwrap().take()
}

#[tauri::command(async)]
fn dismiss_pause(sh: Sh) -> Status {
    recorder::dismiss_pause(&sh)
}

#[tauri::command(async)]
fn toggle_recording(app: AppHandle, sh: Sh) -> Result<Status, String> {
    recorder::toggle(&app, &sh)
}

/// Export de l'éditeur à arrêter (un seul à la fois : le bouton devient « Annuler »).
static CANCEL: AtomicBool = AtomicBool::new(false);

#[tauri::command]
fn cancel_export() {
    CANCEL.store(true, Ordering::Relaxed);
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn export_clip(
    app: AppHandle,
    sh: Sh<'_>,
    src: PathBuf,
    ranges: Vec<(f64, f64)>,
    merge: bool,
    crop: Option<media::Crop>,
    mode: String,
    name: String,
    tracks: Option<Vec<(usize, f64, bool)>>,
) -> Result<Vec<PathBuf>, String> {
    let src = owned(&sh, &src)?;
    let cfg = sh.cfg();
    let (session, done) = (src.clone(), ranges.clone());
    let bar = app.clone();
    CANCEL.store(false, Ordering::Relaxed);
    let out = tauri::async_runtime::spawn_blocking(move || {
        let game = media::read_meta(&src).game;
        let parts: Vec<_> = ranges.iter().map(|&(s, e)| (src.clone(), s, e)).collect();
        let groups: Vec<Vec<_>> = if merge || parts.len() == 1 { vec![parts] } else { parts.into_iter().map(|p| vec![p]).collect() };
        let n = groups.len();
        let total: f64 = ranges.iter().map(|(s, e)| e - s).sum();
        let (mut before, mut made) = (0.0, vec![]);
        for (i, g) in groups.into_iter().enumerate() {
            let name = if n > 1 && !name.is_empty() { format!("{name} {}", i + 1) } else { name.clone() };
            let last = std::cell::Cell::new(-1);
            let progress = |t: f64| {
                let pct = ((before + t) / total * 100.0).clamp(0.0, 99.0) as i32;
                if last.replace(pct) != pct {
                    let _ = bar.emit_to("main", "export-progress", pct);
                }
                !CANCEL.load(Ordering::Relaxed)
            };
            match media::export(&cfg, &g, crop.clone(), &mode, &name, tracks.as_deref(), &game, &progress) {
                Ok(p) => made.push(p),
                Err(e) => {
                    if e == media::CANCELLED {
                        made.iter().for_each(|p: &PathBuf| drop(media::remove(p))); // les clips déjà finis du même lot
                    }
                    return Err(e);
                }
            }
            before += g.iter().map(|p| p.2 - p.1).sum::<f64>();
        }
        Ok(made)
    })
    .await
    .map_err(|e| e.to_string())??;
    // Chaque clip retient de quelle partie il vient (date de fin de la session, passage), pour être rangé avec elle.
    let src_from = if session.starts_with(sh.cfg().sessions_dir()) {
        std::fs::metadata(&session).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| (d.as_secs(), 0.0))
    } else {
        media::read_meta(&session).from.map(|(t, a, _)| (t, a))
    };
    if let Some((t, off)) = src_from {
        for (i, p) in out.iter().enumerate().filter(|(_, p)| p.starts_with(sh.cfg().clips_dir())) {
            let (s, e) = if out.len() == 1 { (done[0].0, done[done.len() - 1].1) } else { done[i] };
            media::set_from(p, (t, off + s, off + e));
        }
    }
    media::add_clipped(&session, &done);
    let _ = app.emit("media-changed", ());
    Ok(out)
}

#[tauri::command(async)]
fn set_favorite(app: AppHandle, sh: Sh, path: PathBuf, on: bool) -> Result<(), String> {
    media::set_favorite(&owned(&sh, &path)?, on);
    let _ = app.emit("media-changed", ());
    Ok(())
}

#[tauri::command]
fn set_markers(sh: Sh, path: PathBuf, markers: Vec<f64>) -> Result<(), String> {
    media::set_markers(&owned(&sh, &path)?, markers);
    Ok(())
}

#[derive(serde::Serialize)]
struct Track {
    label: String,
    path: Option<PathBuf>,
}

#[tauri::command]
async fn audio_tracks(sh: Sh<'_>, path: PathBuf) -> Result<Vec<Track>, String> {
    let path = owned(&sh, &path)?;
    let cfg = sh.cfg();
    let t = tauri::async_runtime::spawn_blocking(move || media::extract_tracks(&cfg, &path)).await.map_err(|e| e.to_string())?;
    Ok(t.into_iter().map(|(label, path)| Track { label, path }).collect())
}

/// Piste du micro sans son bruit, pour l'écouter avant d'exporter.
#[tauri::command]
async fn clean_track(sh: Sh<'_>, path: PathBuf, track: usize) -> Result<PathBuf, String> {
    let (path, cfg) = (owned(&sh, &path)?, sh.cfg());
    tauri::async_runtime::spawn_blocking(move || media::clean_track(&cfg, &path, track)).await.map_err(|e| e.to_string())?
}

/// Forme d'onde, 10 valeurs par seconde.
#[tauri::command]
async fn waveform(sh: Sh<'_>, path: PathBuf) -> Result<Vec<u8>, String> {
    let (path, cfg) = (owned(&sh, &path)?, sh.cfg());
    tauri::async_runtime::spawn_blocking(move || media::waveform(&cfg, &path)).await.map_err(|e| e.to_string())?
}

/// Forme d'onde de chaque piste audio, pour les afficher séparément sous la frise.
#[tauri::command]
async fn track_waves(sh: Sh<'_>, path: PathBuf) -> Result<Vec<Vec<u8>>, String> {
    let (path, cfg) = (owned(&sh, &path)?, sh.cfg());
    tauri::async_runtime::spawn_blocking(move || media::track_waves(&cfg, &path)).await.map_err(|e| e.to_string())?
}

/// Découper un clip sur place (les sessions ne se remplacent pas).
#[tauri::command(async)]
fn replace_clip(app: AppHandle, sh: Sh, path: PathBuf, with: PathBuf, start: f64, end: f64) -> Result<PathBuf, String> {
    let cfg = sh.cfg();
    let (path, with) = (owned(&sh, &path)?, owned(&sh, &with)?);
    if !path.starts_with(cfg.clips_dir()) || !with.starts_with(cfg.clips_dir()) {
        return Err("Seul un clip se découpe sur place".into());
    }
    let out = media::replace_clip(&cfg, &path, &with, start, end)?;
    let _ = app.emit("media-changed", ());
    Ok(out)
}

#[tauri::command(async)]
fn delete_media(app: AppHandle, sh: Sh, path: PathBuf) -> Result<(), String> {
    media::trash(&sh.cfg(), &owned(&sh, &path)?)?;
    let _ = app.emit("media-changed", ());
    Ok(())
}

/// Chemin d'un élément de « Supprimés récemment » (refuse tout le reste).
fn trashed(sh: &Shared, path: &Path) -> Result<PathBuf, String> {
    let p = owned(sh, path)?;
    if !p.starts_with(sh.cfg().trash_dir()) {
        return Err("Pas dans Supprimés récemment".into());
    }
    Ok(p)
}

#[tauri::command(async)]
fn restore_media(app: AppHandle, sh: Sh, path: PathBuf) -> Result<PathBuf, String> {
    let to = media::restore(&sh.cfg(), &trashed(&sh, &path)?)?;
    let _ = app.emit("media-changed", ());
    Ok(to)
}

#[tauri::command(async)]
fn purge_media(app: AppHandle, sh: Sh, path: PathBuf) -> Result<(), String> {
    media::remove(&trashed(&sh, &path)?).map_err(|e| e.to_string())?;
    let _ = app.emit("media-changed", ());
    Ok(())
}

#[tauri::command(async)]
fn rename_media(app: AppHandle, sh: Sh, path: PathBuf, new_name: String) -> Result<PathBuf, String> {
    let to = media::rename(&owned(&sh, &path)?, &new_name)?;
    let _ = app.emit("media-changed", ());
    Ok(to)
}

#[tauri::command]
async fn snapshot(sh: Sh<'_>, path: PathBuf, t: f64, crop: Option<media::Crop>) -> Result<PathBuf, String> {
    let path = owned(&sh, &path)?;
    let cfg = sh.cfg();
    tauri::async_runtime::spawn_blocking(move || media::snapshot(&cfg, &path, t, crop)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn reveal(sh: Sh, path: PathBuf) -> Result<(), String> {
    let root = std::fs::canonicalize(&sh.cfg().videos_dir).map_err(|e| e.to_string())?;
    let p = std::fs::canonicalize(&path).map_err(|e| e.to_string())?;
    if !p.starts_with(root) {
        return Err("Fichier hors du dossier Clippy".into());
    }
    // Seul le chemin est entre guillemets : avec « "/select,C:\a b" » (ce que fait .arg), l'Explorateur ouvre Documents.
    std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn get_config(sh: Sh) -> Config {
    sh.cfg()
}

/// Encodeurs qui marchent sur ce PC, à proposer dans les Réglages.
#[tauri::command(async)]
fn list_encoders(sh: Sh) -> Vec<&'static str> {
    media::encoders(&sh.cfg())
}

#[tauri::command]
fn default_config() -> Config {
    Config::default()
}

#[tauri::command(async)]
fn set_config(sh: Sh, config: Config) -> Result<Config, String> {
    let cfg = config.normalized();
    cfg.save().map_err(|e| e.to_string())?;
    apply_autostart(cfg.autostart);
    auto::setup_cs2(&cfg);
    *sh.cfg.lock().unwrap() = cfg.clone();
    win::reload_hotkeys(sh.hotkey_thread.load(std::sync::atomic::Ordering::SeqCst));
    Ok(cfg)
}

/// Fait entendre le volume réglé.
#[tauri::command]
fn test_sound(sh: Sh) {
    win::play(win::Sound::Mark, sh.cfg().sound_volume);
}

/// Raccourcis que Windows a refusés, pour les signaler dans les Réglages.
#[tauri::command]
fn taken_keys(sh: Sh) -> Vec<String> {
    sh.taken_keys.lock().unwrap().clone()
}

#[tauri::command]
async fn list_mics() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(audio::list_mics).await.map_err(|e| e.to_string())
}

fn apply_autostart(on: bool) {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut c = std::process::Command::new("reg");
    if on {
        let exe = std::env::current_exe().unwrap_or_default();
        c.args(["add", key, "/v", "Clippy", "/t", "REG_SZ", "/f", "/d"]).arg(format!("\"{}\" --hidden", exe.display()));
    } else {
        c.args(["delete", key, "/v", "Clippy", "/f"]);
    }
    let _ = c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(recorder::NO_WINDOW).status();
}

/// Blanche en veille, rouge pendant l'enregistrement : zone de notification, fenêtre et barre des tâches. Sur le fil principal.
fn set_icons(app: &AppHandle, rec: bool) {
    if let Some(t) = app.tray_by_id("tray") {
        let _ = t.set_icon(Some(if rec { include_image!("icons/tray-rec.png") } else { include_image!("icons/tray-veille.png") }));
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_icon(if rec { include_image!("icons/app-rec.png") } else { include_image!("icons/64x64.png") });
        if let Ok(h) = w.hwnd() {
            win::big_icon_from_small(h.0 as isize);
        }
    }
}

/// La fenêtre est détruite à la fermeture (WebView2 libère sa RAM) et recréée à la demande.
fn open_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("Clippy")
        .inner_size(1200.0, 780.0)
        .min_inner_size(900.0, 600.0)
        .focused(std::env::var_os("CLIPPY_NOFOCUS").is_none()) // tests : ne pas voler le focus au jeu
        .build();
    set_icons(app, app.state::<Arc<Shared>>().recording_path().is_some());
}

// shortcut: chemin du dépôt figé à la compilation, à revoir si Clippy tourne un jour sur un autre PC
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// Lance outils/maj.ps1 (pull GitHub, compilation, installation, relance) et quitte Clippy.
fn start_update(app: &AppHandle, auto: bool) -> Result<(), String> {
    if app.state::<Arc<Shared>>().recording_path().is_some() {
        return Err("Arrête l'enregistrement avant de mettre à jour".into());
    }
    if app.state::<Arc<Shared>>().finishing.load(Ordering::SeqCst) > 0 {
        return Err("La dernière session se termine : réessaie dans un instant".into());
    }
    let script = repo().join("outils/maj.ps1");
    if !script.exists() {
        return Err(format!("Script introuvable : {}", script.display()));
    }
    let style = if auto { "Minimized" } else { "Normal" };
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", style, "-File"])
        .arg(script)
        .creation_flags(0x10) // CREATE_NEW_CONSOLE : fenêtre visible pendant la compilation
        .spawn()
        .map_err(|e| e.to_string())?;
    quit(app);
    Ok(())
}

#[tauri::command]
fn update(app: AppHandle) -> Result<(), String> {
    start_update(&app, false)
}

fn newest(p: &Path) -> Option<std::time::SystemTime> {
    let m = std::fs::metadata(p).ok()?;
    if m.is_file() {
        return m.modified().ok();
    }
    std::fs::read_dir(p).ok()?.flatten().filter_map(|e| newest(&e.path())).max()
}

/// Clé de la version à installer si le code est plus récent que ce Clippy
/// (modifié ici, ou poussé sur GitHub depuis un autre PC), sinon None.
fn outdated() -> Option<String> {
    let r = repo();
    let built = std::env::current_exe().ok()?.metadata().ok()?.modified().ok()?;
    let src = ["src-tauri/src", "src-tauri/Cargo.toml", "src-tauri/tauri.conf.json", "src-tauri/installer-hooks.nsh", "ui"]
        .iter()
        .filter_map(|p| newest(&r.join(p)))
        .max()?;
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&r)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .creation_flags(recorder::NO_WINDOW)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    git(&["fetch", "-q", "origin"]);
    let behind = git(&["rev-list", "--count", "HEAD..@{u}"]).is_some_and(|n| n != "0");
    (src > built || behind).then(|| format!("{src:?} {}", git(&["rev-parse", "@{u}"]).unwrap_or_default()))
}

/// Toutes les 2 min, se met à jour si le code a changé, mais seulement au repos :
/// ni enregistrement, ni jeu en pause, ni fenêtre Clippy ouverte.
fn auto_update(app: AppHandle) {
    let stamp = config::data_dir().join("maj-tentee.txt");
    let mut wait = 120;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(wait));
        wait = 120;
        let sh = app.state::<Arc<Shared>>();
        let open = app.get_webview_window("main").is_some_and(|w| w.is_visible().unwrap_or(false));
        if sh.recording_path().is_some() || sh.finishing.load(Ordering::SeqCst) > 0 || sh.paused() || open {
            continue;
        }
        let Some(key) = outdated() else { continue };
        // Une seule tentative par version : un échec de compilation ne relance pas en boucle.
        if std::fs::read_to_string(&stamp).ok().as_deref() == Some(key.as_str()) {
            continue;
        }
        let _ = std::fs::write(&stamp, &key);
        let _ = start_update(&app, true);
    }
}

/// À part du fil principal : finaliser une session prend du temps, et l'interface attendrait.
fn quit(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let sh = app.state::<Arc<Shared>>().inner().clone();
        let rec = sh.rec.lock().unwrap().take();
        if let Some(rec) = rec {
            recorder::finish(&app, &sh, rec);
        }
        // Sessions précédentes encore en cours de finition (réparation, clips à couper).
        for _ in 0..90 {
            if sh.finishing.load(Ordering::SeqCst) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        app.exit(0);
    });
}

fn main() {
    // Identifiant différent de celui des raccourcis : sinon la barre des tâches montre leur icône, figée, et jamais le rouge.
    let _ = unsafe { windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("fr.ianouu.clippy.fenetre")) };
    config::keep_window_data();
    let cfg = Config::load();
    if !config::data_dir().join("config.json").exists() {
        let _ = cfg.save();
    }
    apply_autostart(cfg.autostart);
    let shared = Shared::new(cfg);
    let hidden = std::env::args().any(|a| a == "--hidden");

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            // `clippy.exe --update` (lancé par Claude après un changement) : mise à jour + relance tout de suite,
            // refusée pendant un enregistrement (auto_update s'en chargera au repos).
            if args.iter().any(|a| a == "--update") {
                let _ = start_update(app, true);
            } else {
                open_window(app);
            }
        }))
        .manage(shared.clone())
        .invoke_handler(tauri::generate_handler![
            list_media, status, toggle_recording, dismiss_pause, share_discord, share_link, unshare_link, track_waves, replace_clip, covered, list_sources, record_source, source_thumb, export_clip, cancel_export, delete_media, restore_media, purge_media, overlay_note, open_clip, take_open, rename_media, reveal, get_config, default_config, set_config, list_encoders, list_mics, taken_keys, test_sound, menu::menu_action, menu::menu_backdrop, set_markers, set_favorite, audio_tracks, clean_track, snapshot, waveform, update
        ])
        .setup(move |app| {
            let h = app.handle().clone();
            let open = MenuItem::with_id(app, "open", "Ouvrir Clippy", true, None::<&str>)?;
            let rec = MenuItem::with_id(app, "rec", "Enregistrer / Arrêter", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
            TrayIconBuilder::with_id("tray")
                .icon(include_image!("icons/tray-veille.png"))
                .tooltip("Clippy")
                .menu(&Menu::with_items(app, &[&open, &rec, &quit_i])?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "open" => open_window(app),
                    // À part : démarrer prend jusqu'à quelques secondes, et l'interface attendrait.
                    "rec" => {
                        let app = app.clone();
                        std::thread::spawn(move || drop(recorder::toggle(&app, &app.state::<Arc<Shared>>())));
                    }
                    "quit" => quit(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        open_window(tray.app_handle());
                    }
                })
                .build(app)?;
            // On lit l'état dans le message et on passe la main sans attendre : `status` est parfois émis avec le verrou de `rec` tenu.
            let hi = h.clone();
            app.listen_any("status", move |e| {
                let (app, rec) = (hi.clone(), e.payload().contains("\"recording\":true"));
                let _ = hi.run_on_main_thread(move || set_icons(&app, rec));
            });
            overlay::create(&h);
            menu::create(&h);
            recorder::warm_up(shared.cfg());
            recorder::spawn(h.clone(), shared.clone());
            auto::spawn(h.clone(), shared.clone());
            let hu = h.clone();
            std::thread::spawn(move || auto_update(hu));
            #[cfg(debug_assertions)]
            if std::env::args().any(|a| a == "--selftest") {
                recorder::selftest(h.clone(), shared.clone());
            }
            #[cfg(debug_assertions)]
            if let Some(hwnd) = std::env::var("CLIPPY_TEST_HWND").ok().and_then(|v| v.parse().ok()) {
                recorder::selftest_follow(h.clone(), shared.clone(), hwnd);
            }
            if std::env::args().any(|a| a == "--update") {
                let hu = h.clone();
                std::thread::spawn(move || drop(start_update(&hu, true)));
            } else if !hidden {
                open_window(&h);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("démarrage de Clippy");

    app.run(|_, e| {
        // Fermer la fenêtre ne quitte pas : Clippy reste dans la zone de notification.
        if let RunEvent::ExitRequested { api, code: None, .. } = e {
            api.prevent_exit();
        }
    });
}
