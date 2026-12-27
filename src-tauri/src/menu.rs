//! Menu en jeu, ouvert par une touche : repère et arrêt pendant un enregistrement, choix de la source sinon.
//! Il prend le focus (le jeu rend la souris), le redonne en se fermant, et reste invisible dans les vidéos.
use crate::recorder::{self, Shared};
use crate::win;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowLongPtrW, IsIconic, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST,
    SetWindowDisplayAffinity, SWP_NOACTIVATE, SWP_NOSIZE, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, WDA_NONE, WS_EX_TOOLWINDOW,
};

/// Fenêtre à qui rendre le focus.
static BACK: AtomicIsize = AtomicIsize::new(0);
static MON: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });
/// L'écran juste avant l'ouverture (BMP), flouté et assombri derrière le menu.
// shortcut: image figée, le jeu ne bouge plus derrière le menu ; à revoir si on y reste longtemps.
static BACKDROP: Mutex<Vec<u8>> = Mutex::new(vec![]);

fn window(app: &AppHandle) -> Option<(WebviewWindow, HWND)> {
    let w = app.get_webview_window("menu")?;
    let h = HWND(w.hwnd().ok()?.0);
    Some((w, h))
}

/// Créée cachée au lancement, pour s'ouvrir sans attendre.
pub fn create(app: &AppHandle) {
    let built = WebviewWindowBuilder::new(app, "menu", WebviewUrl::App("menu.html".into()))
        .title("Menu Clippy")
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .transparent(true)
        .build();
    if built.is_err() {
        return;
    }
    if let Some((_, h)) = window(app) {
        crate::overlay::hide_from_capture(h);
        // Sans l'animation de Windows à l'ouverture et à la fermeture : `menu.js` fait son propre fondu.
        let off = windows::core::BOOL::from(true);
        let _ = unsafe { DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as *const _, size_of_val(&off) as u32) };
    }
}

/// Touche du menu : l'ouvre sur l'écran de la fenêtre active, ou le ferme.
pub fn toggle(app: &AppHandle, sh: &Arc<Shared>) {
    let Some((w, h)) = window(app) else { return };
    if w.is_visible().unwrap_or(false) {
        let _ = app.emit_to("menu", "menu-close", ()); // le fondu d'abord, puis `menu_action`
        return;
    }
    let front = unsafe { GetForegroundWindow() };
    let Some(mon) = win::window_monitor(front.0 as isize).or_else(|| win::screens().first().map(|s| s.rect)) else { return };
    // Tests : CLIPPY_NOFOCUS=1 l'ouvre sur le dernier écran sans prendre le focus.
    let quiet = cfg!(debug_assertions) && std::env::var_os("CLIPPY_NOFOCUS").is_some();
    let mon = if quiet { win::screens().last().map_or(mon, |s| s.rect) } else { mon };
    BACK.store(front.0 as isize, Ordering::Relaxed);
    *MON.lock().unwrap() = mon;
    let (cfg, status) = (sh.cfg(), sh.status());
    let game = win::describe(front).filter(|f| win::is_game(f, &cfg)).map(|f| recorder::game_name(&f.exe));
    // Moitié de la taille : sous le flou, la différence ne se voit pas.
    *BACKDROP.lock().unwrap() = win::thumbnail(0, mon, (mon.right - mon.left) / 2).unwrap_or_default();
    let _ = app.emit_to("menu", "menu", serde_json::json!({ "status": status, "game": game, "markerKey": cfg.marker_hotkey, "recordKey": cfg.record_hotkey, "shotKey": cfg.shot_hotkey }));
    open(&w, h, mon, quiet);
}

fn open(w: &WebviewWindow, h: HWND, mon: RECT, quiet: bool) {
    unsafe {
        // Cachée puis remontrée, une fenêtre exclue de la capture y devient un rectangle noir, qui cache le jeu (Windows 10).
        // Repartir de zéro à chaque ouverture, avant de la montrer, l'évite.
        let _ = SetWindowDisplayAffinity(h, WDA_NONE);
        crate::overlay::hide_from_capture(h);
        // D'abord sur le bon écran : une échelle différente y change la taille.
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), mon.left, mon.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), mon.left, mon.top, mon.right - mon.left, mon.bottom - mon.top, SWP_NOACTIVATE);
        if quiet {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            return;
        }
        let _ = w.show();
        // Après `show`, qui réécrit les styles : absent d'Alt+Tab.
        SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_TOOLWINDOW.0 as isize);
        crate::overlay::hide_from_capture(h);
        let _ = SetForegroundWindow(h);
    }
    let _ = w.set_focus();
}

/// Rend le focus au jeu, puis s'efface (dans cet ordre : seule la fenêtre active a le droit de le donner).
fn close(app: &AppHandle) {
    let back = HWND(BACK.load(Ordering::Relaxed) as *mut _);
    unsafe {
        if IsIconic(back).as_bool() {
            let _ = ShowWindow(back, SW_RESTORE); // plein écran exclusif : perdre le focus l'a réduit
        }
        let _ = SetForegroundWindow(back);
    }
    hide(app);
}

fn hide(app: &AppHandle) {
    let Some((w, h)) = window(app) else { return };
    let _ = w.hide();
    let _ = unsafe { ShowWindow(h, SW_HIDE) }; // ouverte sans focus (tests), Tauri la croit déjà cachée
}

#[tauri::command]
pub fn menu_backdrop() -> tauri::ipc::Response {
    tauri::ipc::Response::new(std::mem::take(&mut *BACKDROP.lock().unwrap()))
}

/// Bouton du menu : il se ferme d'abord, l'action vise alors le jeu revenu au premier plan.
#[tauri::command(async)]
pub fn menu_action(app: AppHandle, sh: tauri::State<Arc<Shared>>, action: String, id: i64) {
    if action == "hide" {
        return hide(&app); // une autre fenêtre a déjà pris le focus
    }
    close(&app);
    if action == "close" {
        return;
    }
    std::thread::sleep(Duration::from_millis(200));
    let res = match action.as_str() {
        "marker" => {
            recorder::on_hotkey(&app, &sh, win::HOTKEY_MARKER);
            Ok(())
        }
        "shot" => {
            recorder::on_hotkey(&app, &sh, win::HOTKEY_SHOT);
            Ok(())
        }
        "toggle" => recorder::toggle(&app, &sh).map(drop),
        kind => recorder::record_source(&app, &sh, kind, id).map(drop),
    };
    if let Err(e) = res {
        crate::overlay::show(&app, *MON.lock().unwrap(), "end", "Pas d'enregistrement", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Menu ouvert trois fois par-dessus un faux jeu en plein écran, sur le dernier écran : la capture voit le jeu, pas du noir.
    /// `cargo test menu_over_game -- --ignored --nocapture` ; `CLIPPY_FOCUS=1` : prend le focus, comme en vrai.
    #[test]
    #[ignore]
    fn menu_over_game() {
        let app = tauri::Builder::default().any_thread().invoke_handler(tauri::generate_handler![menu_backdrop]).build(tauri::generate_context!()).unwrap();
        create(app.handle());
        let h = app.handle().clone();
        std::thread::spawn(move || {
            let cfg = crate::config::Config::load();
            let s = win::screens().pop().unwrap();
            let r = s.rect;
            let mut game = std::process::Command::new(std::path::Path::new(&cfg.ffmpeg).with_file_name("ffplay.exe"))
                .env("SDL_WINDOW_NO_ACTIVATION_WHEN_SHOWN", "1")
                .args(["-v", "quiet", "-noborder", "-left", &r.left.to_string(), "-top", &r.top.to_string()])
                .args(["-f", "lavfi", &format!("testsrc2=size={}x{}:rate=60", s.w, s.h)])
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_secs(3));
            // Lumière moyenne de la dernière image d'une seconde de capture.
            let light = || {
                let out = crate::media::ffmpeg(&cfg)
                    .args(["-f", "lavfi", "-i", &format!("ddagrab=output_idx={}:framerate=10", s.idx), "-t", "1"])
                    .args(["-vf", "hwdownload,format=bgra,scale=64:36", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
                    .stdout(std::process::Stdio::piped())
                    .output()
                    .unwrap()
                    .stdout;
                out.chunks(64 * 36).last().map_or(0, |f| f.iter().map(|&p| p as u32).sum::<u32>() / f.len() as u32)
            };
            let alone = light();
            let mut seen = vec![];
            for _ in 0..3 {
                *BACKDROP.lock().unwrap() = win::thumbnail(0, r, s.w / 2).unwrap_or_default();
                let _ = h.emit_to("menu", "menu", serde_json::json!({ "status": { "recording": true, "game": "Essai", "since": 0 } }));
                let (w, win) = window(&h).unwrap();
                open(&w, win, r, std::env::var_os("CLIPPY_FOCUS").is_none());
                std::thread::sleep(Duration::from_secs(1));
                seen.push((w.is_visible().unwrap_or(false), light()));
                hide(&h);
                std::thread::sleep(Duration::from_millis(400));
            }
            let _ = game.kill();
            let ok = alone > 60 && seen.iter().all(|(shown, l)| *shown && l.abs_diff(alone) < 10);
            println!("jeu seul {alone}, menu ouvert {seen:?} : {}", if ok { "ok" } else { "RATÉ" });
            std::process::exit(!ok as i32);
        });
        app.run(|_, _| {});
    }
}
