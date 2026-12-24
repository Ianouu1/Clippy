//! Bandeau en jeu : 5 s au début et à la fin d'un enregistrement, 2 s pour un repère ou un clip.
//! Il ne prend jamais le focus (le jeu reste au premier plan), laisse passer la souris
//! et est exclu de la capture d'écran : il n'apparaît pas dans les vidéos.
//! Seule exception : « Clip prêt » (8 s) prend la souris pour ses boutons Ouvrir / Discord / Supprimer.
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, SW_SHOWNOACTIVATE, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE,
    WDA_EXCLUDEFROMCAPTURE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

const W: f64 = 320.0;
const H: f64 = 60.0;
const AWAY: i32 = -32000;
static SHOWN: AtomicU32 = AtomicU32::new(0);
/// Écran du dernier bandeau, pour les retours des boutons de « Clip prêt ».
static MON: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });

fn hwnd(app: &AppHandle) -> Option<(HWND, f64)> {
    let w = app.get_webview_window("overlay")?;
    Some((HWND(w.hwnd().ok()?.0), w.scale_factor().unwrap_or(1.0)))
}

/// Créée une fois au lancement, hors de l'écran : la montrer = la déplacer, sans jamais l'activer.
pub fn create(app: &AppHandle) {
    let built = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false) // visible à la création = activée par Windows : vole le focus au jeu
        .inner_size(W, H)
        .build();
    let Ok(w) = built else { return };
    let Some((h, _)) = hwnd(app) else { return };
    unsafe {
        // Avant set_ignore_cursor_events : une fois la fenêtre « layered », Windows refuse l'exclusion (erreur 8).
        // Tests : CLIPPY_OVERLAY_CAPTURE=1 la laisse visible dans les captures pour vérifier son rendu.
        if !(cfg!(debug_assertions) && std::env::var_os("CLIPPY_OVERLAY_CAPTURE").is_some()) {
            let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
        }
    }
    let _ = w.set_ignore_cursor_events(true);
    unsafe {
        // Après : Tauri réécrit les styles étendus quand on change le passage de la souris.
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), AWAY, AWAY, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
    }
}

/// Souris prise par le bandeau (boutons) ou laissée au jeu.
fn clickable(app: &AppHandle, h: HWND, on: bool) {
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.set_ignore_cursor_events(!on);
    }
    unsafe {
        // Tauri réécrit les styles étendus à chaque changement : on remet « jamais activée », et l'exclusion de la capture.
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
        if on && !(cfg!(debug_assertions) && std::env::var_os("CLIPPY_OVERLAY_CAPTURE").is_some()) {
            let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
        }
    }
}

/// Affiche `title` / `sub` en haut à droite de l'écran `mon`. `kind` : rec, end, mk ou clip (pastille).
/// À part : lire la fenêtre attend le fil principal, qui attend parfois le verrou de `rec` tenu par l'appelant.
pub fn show(app: &AppHandle, mon: RECT, kind: &str, title: &str, sub: &str) {
    let (app, mon, kind, title, sub) = (app.clone(), mon, kind.to_string(), title.to_string(), sub.to_string());
    std::thread::spawn(move || display(&app, mon, &kind, &title, &sub, ""));
}

/// Clip instantané écrit : bandeau cliquable avec Ouvrir, Copier pour Discord, Supprimer.
pub fn clip_ready(app: &AppHandle, mon: RECT, path: &std::path::Path) {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    display(app, mon, "ready", "Clip prêt", &name, &path.to_string_lossy());
}

/// Retour d'un bouton de « Clip prêt », sur le même écran.
pub fn note(app: &AppHandle, kind: &str, title: &str, sub: &str) {
    let mon = *MON.lock().unwrap();
    display(app, mon, kind, title, sub, "");
}

fn display(app: &AppHandle, mon: RECT, kind: &str, title: &str, sub: &str, path: &str) {
    let Some((h, scale)) = hwnd(app) else { return };
    *MON.lock().unwrap() = mon;
    let _ = app.emit_to("overlay", "overlay", (kind, title, sub, path));
    let ready = kind == "ready";
    clickable(app, h, ready);
    let secs = match kind { "rec" | "end" => 5, "ready" => 8, _ => 2 };
    let id = SHOWN.fetch_add(1, Ordering::Relaxed) + 1;
    let (w, m) = ((W * scale) as i32, (20.0 * scale) as i32);
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), mon.right - w - m, mon.top + m, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
    let (h, app) = (h.0 as isize, app.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        if SHOWN.load(Ordering::Relaxed) == id {
            if ready {
                clickable(&app, HWND(h as *mut _), false);
            }
            unsafe {
                let _ = SetWindowPos(HWND(h as *mut _), Some(HWND_TOPMOST), AWAY, AWAY, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    });
}
