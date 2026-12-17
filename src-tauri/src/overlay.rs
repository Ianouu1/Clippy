//! Bandeau en jeu : 5 s au début et à la fin d'un enregistrement, 2 s pour un repère ou un clip.
//! Il ne prend jamais le focus (le jeu reste au premier plan), laisse passer la souris
//! et est exclu de la capture d'écran : il n'apparaît pas dans les vidéos.
use std::sync::atomic::{AtomicU32, Ordering};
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

/// Affiche `title` / `sub` en haut à droite de l'écran `mon`. `kind` : rec, end, mk ou clip (pastille).
pub fn show(app: &AppHandle, mon: RECT, kind: &str, title: &str, sub: &str) {
    let Some((h, scale)) = hwnd(app) else { return };
    let _ = app.emit_to("overlay", "overlay", (kind, title, sub));
    let secs = if matches!(kind, "rec" | "end") { 5 } else { 2 };
    let id = SHOWN.fetch_add(1, Ordering::Relaxed) + 1;
    let (w, m) = ((W * scale) as i32, (20.0 * scale) as i32);
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), mon.right - w - m, mon.top + m, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
    let h = h.0 as isize;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        if SHOWN.load(Ordering::Relaxed) == id {
            unsafe {
                let _ = SetWindowPos(HWND(h as *mut _), Some(HWND_TOPMOST), AWAY, AWAY, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    });
}
