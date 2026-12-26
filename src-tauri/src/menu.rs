//! Menu en jeu, ouvert par une touche : repère et arrêt pendant un enregistrement, choix de la source sinon.
//! Il prend le focus (le jeu rend la souris), le redonne en se fermant, et reste invisible dans les vidéos.
use crate::recorder::{self, Shared};
use crate::win;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowLongPtrW, IsIconic, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOSIZE, SW_RESTORE, WS_EX_TOOLWINDOW,
};

const IDLE: (f64, f64) = (700.0, 480.0);
const RECORDING: (f64, f64) = (420.0, 124.0);
/// Fenêtre à qui rendre le focus.
static BACK: AtomicIsize = AtomicIsize::new(0);
static MON: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });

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
        .background_color(tauri::window::Color(22, 23, 25, 255))
        .inner_size(IDLE.0, IDLE.1)
        .build();
    let Ok(w) = built else { return };
    if let Some((_, h)) = window(app) {
        crate::overlay::hide_from_capture(h);
    }
    let me = w.clone();
    w.on_window_event(move |e| {
        // Clic à côté : la fenêtre cliquée a déjà le focus, il suffit de s'effacer.
        if let WindowEvent::Focused(false) = e {
            let _ = me.hide();
        }
    });
}

/// Touche du menu : l'ouvre sur l'écran de la fenêtre active, ou le ferme.
pub fn toggle(app: &AppHandle, sh: &Arc<Shared>) {
    let Some((w, h)) = window(app) else { return };
    if w.is_visible().unwrap_or(false) {
        return close(app);
    }
    let front = unsafe { GetForegroundWindow() };
    let Some(mon) = win::window_monitor(front.0 as isize).or_else(|| win::screens().first().map(|s| s.rect)) else { return };
    BACK.store(front.0 as isize, Ordering::Relaxed);
    *MON.lock().unwrap() = mon;
    let (cfg, status) = (sh.cfg(), sh.status());
    let recording = sh.recording_path().is_some();
    let game = win::describe(front).filter(|f| win::is_game(f, &cfg)).map(|f| recorder::game_name(&f.exe));
    let _ = app.emit_to("menu", "menu", serde_json::json!({ "status": status, "game": game, "markerKey": cfg.marker_hotkey, "recordKey": cfg.record_hotkey }));
    unsafe {
        // D'abord sur le bon écran : son échelle décide ensuite de la taille.
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), mon.left, mon.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        let scale = w.scale_factor().unwrap_or(1.0);
        let (lw, lh) = if recording { RECORDING } else { IDLE };
        let (pw, ph) = ((lw * scale) as i32, (lh * scale) as i32);
        let (x, y) = (mon.left + (mon.right - mon.left - pw) / 2, mon.top + (mon.bottom - mon.top - ph) / 2);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE);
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
    let Some((w, _)) = window(app) else { return };
    let back = HWND(BACK.load(Ordering::Relaxed) as *mut _);
    unsafe {
        if IsIconic(back).as_bool() {
            let _ = ShowWindow(back, SW_RESTORE); // plein écran exclusif : perdre le focus l'a réduit
        }
        let _ = SetForegroundWindow(back);
    }
    let _ = w.hide();
}

/// Bouton du menu : il se ferme d'abord, l'action vise alors le jeu revenu au premier plan.
#[tauri::command(async)]
pub fn menu_action(app: AppHandle, sh: tauri::State<Arc<Shared>>, action: String, id: i64) {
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
        "toggle" => recorder::toggle(&app, &sh).map(drop),
        kind => recorder::record_source(&app, &sh, kind, id).map(drop),
    };
    if let Err(e) = res {
        crate::overlay::show(&app, *MON.lock().unwrap(), "end", "Pas d'enregistrement", &e);
    }
}
