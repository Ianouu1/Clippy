//! Tout ce qui parle à Win32 : détection du jeu au premier plan, écrans DXGI, raccourcis globaux, divers.
use crate::config::{matches, Config};
use windows::core::PWSTR;
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowRect, GetWindowThreadProcessId,
    PostThreadMessageW, MSG, WM_APP, WM_HOTKEY,
};

#[derive(Clone)]
pub struct Foreground {
    pub hwnd: isize,
    pub pid: u32,
    pub exe: String,
    pub monitor: RECT,
    pub fullscreen: bool,
}

/// Fenêtre au premier plan + infos utiles. Coût : quelques appels système, ~µs.
pub fn foreground() -> Option<Foreground> {
    describe(unsafe { GetForegroundWindow() })
}

/// Infos d'une fenêtre (None : invalide, à Clippy, ou bureau / barre des tâches).
pub fn describe(hwnd: HWND) -> Option<Foreground> {
    unsafe {
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        if matches!(class_name(hwnd).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return None;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        // Plein écran ou fenêtré sans bordure : la fenêtre couvre tout l'écran.
        let covers = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        let exclusive = SHQueryUserNotificationState().map(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN).unwrap_or(false);
        Some(Foreground { hwnd: hwnd.0 as isize, pid, exe: exe_name(pid).unwrap_or_default(), monitor: m, fullscreen: covers || exclusive })
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    String::from_utf16_lossy(&class[..n])
}

/// Un jeu = liste blanche, ou, hors liste noire, plein écran ou jeu connu de Windows (même en fenêtre).
/// Un process illisible (anti-cheat) passe si plein écran.
pub fn is_game(fg: &Foreground, cfg: &Config) -> bool {
    if cfg.whitelist.iter().any(|p| matches(p, &fg.exe)) {
        return true;
    }
    !cfg.blacklist.iter().any(|p| matches(p, &fg.exe)) && (fg.fullscreen || known_game(fg))
}

/// Jeu reconnu sans plein écran : liste de jeux tenue par Windows (mode Jeu), sinon dossier d'une plateforme.
fn known_game(fg: &Foreground) -> bool {
    // Une fenêtre Java classique partage le java.exe de Minecraft, que Windows compte comme un jeu.
    if class_name(HWND(fg.hwnd as *mut _)).starts_with("SunAwt") {
        return false;
    }
    exe_path(fg.pid).is_some_and(|p| !not_a_game(&p) && (in_game_folder(&p) || windows_games().any(|g| g.eq_ignore_ascii_case(&p))))
}

/// Clients et outils que Windows range avec les jeux, ou installés dans les mêmes dossiers.
fn not_a_game(path: &str) -> bool {
    const TOOLS: [&str; 14] = [
        "leagueclient", "riotclient", "riot client", "robloxstudio", "launcher", "crashreport", "crashhandler", "wallpaper32", "wallpaper64",
        "blender", "aseprite", "krita", "obs64", "vrmonitor",
    ];
    let exe = path.rsplit('\\').next().unwrap_or_default().to_lowercase();
    TOOLS.iter().any(|t| exe.contains(t))
}

fn in_game_folder(path: &str) -> bool {
    const FOLDERS: [&str; 7] =
        [r"\steamapps\common\", r"\epic games\", r"\riot games\", r"\gog games\", r"\gog galaxy\games\", r"\xboxgames\", r"\roblox\versions\"];
    let p = path.to_lowercase();
    FOLDERS.iter().any(|f| p.contains(f))
}

/// Exe des jeux déjà vus par Windows (chemins complets).
pub fn windows_games() -> impl Iterator<Item = String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ};
    let mut games = vec![];
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"System\GameConfigStore\Children"), None, KEY_READ, &mut root).is_ok() {
            let mut key = [0u16; 256];
            let mut i = 0;
            while RegEnumKeyW(root, i, Some(&mut key)).is_ok() {
                i += 1;
                let mut buf = [0u16; 1024];
                let mut len = (buf.len() * 2) as u32;
                if RegGetValueW(root, PCWSTR(key.as_ptr()), w!("MatchedExeFullPath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len)).is_ok() {
                    games.push(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]));
                }
            }
            let _ = RegCloseKey(root);
        }
    }
    games.into_iter()
}

/// Dossier de Steam, s'il est installé.
pub fn steam_dir() -> Option<std::path::PathBuf> {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Valve\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len)) }.is_ok();
    ok.then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]).into())
}

pub fn exe_name(pid: u32) -> Option<String> {
    exe_path(pid).map(|p| p.rsplit('\\').next().unwrap_or_default().to_string())
}

pub fn exe_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// (pid, pid du parent, exe) de tous les process.
pub fn processes() -> Vec<(u32, u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let mut procs = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return procs };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            procs.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    procs
}

/// PID du process racine d'une appli multi-process (ex. Discord), pour capturer son son.
pub fn root_process(names: &[&str]) -> Option<u32> {
    let procs = processes();
    let is = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n));
    let ours: Vec<_> = procs.iter().filter(|p| is(&p.2)).collect();
    ours.iter().find(|p| !ours.iter().any(|q| q.0 == p.1)).map(|p| p.0)
}

/// `pid` est un sous-process (même lointain) de `ancestor`.
pub fn descends_from(pid: u32, ancestor: u32) -> bool {
    let procs = processes();
    let mut cur = pid;
    for _ in 0..8 {
        match procs.iter().find(|p| p.0 == cur) {
            Some(p) if p.1 == ancestor => return true,
            Some(p) if p.1 != 0 && p.1 != cur => cur = p.1,
            _ => return false,
        }
    }
    false
}

/// Écran actuel d'une fenêtre ; None si elle a disparu ou est réduite (on ne bascule pas pour ça).
pub fn window_monitor(hwnd: isize) -> Option<RECT> {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
    unsafe {
        let h = windows::Win32::Foundation::HWND(hwnd as *mut _);
        if !IsWindow(Some(h)).as_bool() || IsIconic(h).as_bool() {
            return None;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool().then_some(mi.rcMonitor)
    }
}

pub fn process_alive(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            // Accès refusé = le process existe encore (protégé). Sinon il a disparu.
            return windows::core::Error::from_win32().code().0 as u32 == 0x80070005;
        };
        let mut code = 0;
        let alive = GetExitCodeProcess(h, &mut code).is_ok() && code == 259; // STILL_ACTIVE
        let _ = CloseHandle(h);
        alive
    }
}

/// Index de sortie DXGI (adaptateur 0, celui qu'utilise ddagrab) de l'écran donné.
pub fn output_index(monitor: RECT) -> u32 {
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return 0 };
        let Ok(adapter) = factory.EnumAdapters1(0) else { return 0 };
        let mut i = 0;
        while let Ok(out) = adapter.EnumOutputs(i) {
            if out.GetDesc().map(|d| d.DesktopCoordinates == monitor).unwrap_or(false) {
                return i;
            }
            i += 1;
        }
        0
    }
}

#[derive(serde::Serialize)]
pub struct Screen {
    pub idx: u32,
    pub w: i32,
    pub h: i32,
    pub primary: bool,
    #[serde(skip)]
    pub rect: RECT,
}

/// Écrans de l'adaptateur 0, dans l'ordre de `output_idx` de ddagrab.
// shortcut: un écran branché sur une autre carte (certains portables) n'apparaît pas, à faire si quelqu'un en a besoin.
pub fn screens() -> Vec<Screen> {
    let mut v = vec![];
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return v };
        let Ok(adapter) = factory.EnumAdapters1(0) else { return v };
        let mut i = 0;
        while let Ok(out) = adapter.EnumOutputs(i) {
            if let Ok(d) = out.GetDesc() {
                let r = d.DesktopCoordinates;
                v.push(Screen { idx: i, w: r.right - r.left, h: r.bottom - r.top, primary: r.left == 0 && r.top == 0, rect: r });
            }
            i += 1;
        }
    }
    v
}

#[derive(serde::Serialize)]
pub struct Window {
    pub hwnd: isize,
    pub title: String,
    pub exe: String,
    pub minimized: bool,
}

/// Met la fenêtre choisie au premier plan (rouverte si réduite) : une fenêtre réduite n'envoie aucune image,
/// et si la copie échoue sous Windows 10 on filme l'écran à son emplacement, donc rien ne doit la cacher.
pub fn bring_front(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE,
    };
    unsafe {
        let h = HWND(hwnd as *mut _);
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        // Passage éclair en « toujours au-dessus » : Windows refuse souvent SetForegroundWindow seul.
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        let _ = SetForegroundWindow(h);
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

/// Windows 11 (build ≥ 22000) sait capturer une fenêtre sans le cadre jaune ; Windows 10 l'impose.
pub fn window_capture_borderless() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 16];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len))
    }
    .is_ok();
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    ok && String::from_utf16_lossy(&buf[..n]).parse::<u32>().unwrap_or(0) >= 22000
}

/// Copie en direct d'une fenêtre (miniature DWM, faite par la carte) dans une fenêtre à nous : sous Windows 10,
/// le cadre jaune de la capture entoure cette copie, hors de l'écran, et plus le jeu.
pub struct Mirror {
    pub hwnd: isize,
    thread: u32,
}

impl Mirror {
    /// Contenu de la fenêtre, sans sa barre de titre. `whole` : entier, suivi quand sa taille change ; sinon étiré.
    pub fn new(source: isize, w: i32, h: i32, whole: bool) -> Option<Mirror> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{SetTimer, WM_TIMER};
            let made = mirror_window(source, w, h, whole);
            let _ = tx.send(made.as_ref().ok().map(|(h, _)| Mirror { hwnd: h.0 as isize, thread: GetCurrentThreadId() }));
            let Ok((_, thumb)) = made else { return };
            if whole {
                SetTimer(None, 0, 50, None);
            }
            let mut last = None;
            // Les fenêtres disparaissent avec ce fil, quand `Drop` envoie WM_QUIT.
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_TIMER {
                    fit_mirror(thumb, source, w, h, &mut last);
                }
                windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
            }
        });
        rx.recv().ok().flatten()
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, windows::Win32::UI::WindowsAndMessaging::WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

/// Montre le contenu de la fenêtre, entier et centré dans la copie (bandes noires si sa forme change).
unsafe fn fit_mirror(thumb: isize, source: isize, w: i32, h: i32, last: &mut Option<RECT>) {
    use windows::Win32::Graphics::Dwm::{DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE};
    use windows::Win32::UI::WindowsAndMessaging::IsIconic;
    let (win, mut r) = (HWND(source as *mut _), RECT::default());
    // Réduite : Windows la range à (-32000, -32000), on garde la dernière image.
    if unsafe { IsIconic(win).as_bool() || GetWindowRect(win, &mut r).is_err() } {
        return;
    }
    let Some(f) = content_bounds(source) else { return };
    // Au pair, comme la copie : sinon un contenu de 1017 px serait réduit à 1016, donc flou.
    let (sw, sh) = ((f.right - f.left) & !1, (f.bottom - f.top) & !1);
    let (x, y) = (f.left - r.left, f.top - r.top);
    let src = RECT { left: x, top: y, right: x + sw, bottom: y + sh };
    if sw <= 0 || sh <= 0 || *last == Some(src) {
        return;
    }
    let k = (w as f64 / sw as f64).min(h as f64 / sh as f64);
    let (dw, dh) = ((sw as f64 * k).round() as i32, (sh as f64 * k).round() as i32);
    let (dx, dy) = ((w - dw) / 2, (h - dh) / 2);
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE,
        rcDestination: RECT { left: dx, top: dy, right: dx + dw, bottom: dy + dh },
        rcSource: src,
        ..Default::default()
    };
    if unsafe { DwmUpdateThumbnailProperties(thumb, &props) }.is_ok() {
        *last = Some(src);
    }
}

unsafe fn mirror_window(source: isize, w: i32, h: i32, whole: bool) -> windows::core::Result<(HWND, isize)> {
    use windows::core::w;
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::Graphics::Dwm::{
        DwmRegisterThumbnail, DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, RegisterClassW, SetWindowPos, ShowWindow, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WNDCLASSW, WS_POPUP,
    };
    unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    unsafe {
        let class = w!("ClippyMirror");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: class, ..Default::default() });
        // Un propriétaire caché évite le bouton dans la barre des tâches ; le style « outil » est refusé par la capture.
        let owner = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Clippy"), WS_POPUP, 0, 0, 1, 1, None, None, None, None)?;
        // Un pixel doit rester sur un écran, sinon la capture échoue : coin bas de l'écran le plus à droite.
        let r = screens().into_iter().map(|s| s.rect).max_by_key(|r| r.right).unwrap_or_default();
        let win = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Clippy"), WS_POPUP, r.right - 1, r.bottom - 1, w, h, Some(owner), None, None, None)?;
        let _ = ShowWindow(win, SW_SHOWNOACTIVATE);
        SetWindowPos(win, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
        let thumb = DwmRegisterThumbnail(win, HWND(source as *mut _))?;
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT { left: 0, top: 0, right: w, bottom: h },
            opacity: 255,
            fVisible: true.into(),
            fSourceClientAreaOnly: (!whole).into(),
            ..Default::default()
        };
        DwmUpdateThumbnailProperties(thumb, &props)?;
        if whole {
            fit_mirror(thumb, source, w, h, &mut None);
        }
        Ok((win, thumb))
    }
}

/// Partie visible de la fenêtre, sans l'ombre invisible de Windows.
pub fn frame_bounds(hwnd: isize) -> Option<RECT> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(HWND(hwnd as *mut _), DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32).ok()? };
    Some(r)
}

/// Contenu de la fenêtre, sans la barre de titre ni les bords de Windows (la fenêtre si elle n'en a pas, réduite par exemple).
pub fn content_bounds(hwnd: isize) -> Option<RECT> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let (h, mut r, mut p) = (HWND(hwnd as *mut _), RECT::default(), POINT::default());
    let ok = unsafe { GetClientRect(h, &mut r).is_ok() && ClientToScreen(h, &mut p).as_bool() };
    if !ok || r.right < 16 || r.bottom < 16 {
        return frame_bounds(hwnd);
    }
    Some(RECT { left: p.x, top: p.y, right: p.x + r.right, bottom: p.y + r.bottom })
}

/// Fenêtre réduite, ou recouverte même en partie par la fenêtre active. Seule la fenêtre active compte : les
/// incrustations invisibles (NVIDIA, Discord) couvrent tout l'écran en permanence.
pub fn covered(hwnd: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsIconic;
    if unsafe { IsIconic(HWND(hwnd as *mut _)).as_bool() } {
        return true;
    }
    let front = unsafe { GetForegroundWindow() };
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(front, &mut class) } as usize;
    // Sélecteur Alt+Tab, menu Démarrer, recherche : de passage, la vraie fenêtre vient après.
    if matches!(String::from_utf16_lossy(&class[..n]).as_str(), "MultitaskingViewFrame" | "XamlExplorerHostIslandWindow" | "ForegroundStaging" | "Windows.UI.Core.CoreWindow") {
        return false;
    }
    // `describe` écarte Clippy lui-même, le bureau et la barre des tâches.
    let Some(f) = describe(front) else { return false };
    let (Some(a), Some(b)) = (frame_bounds(hwnd), frame_bounds(f.hwnd)) else { return false };
    // 40 px : deux fenêtres côte à côte peuvent se toucher.
    a.right.min(b.right) - a.left.max(b.left) > 40 && a.bottom.min(b.bottom) - a.top.max(b.top) > 40
}

pub fn window_exists(hwnd: isize) -> bool {
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(HWND(hwnd as *mut _))).as_bool() }
}

/// Existe encore et n'a pas été cachée par son appli (réduite compte comme montrée).
pub fn window_shown(hwnd: isize) -> bool {
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(HWND(hwnd as *mut _)).as_bool() }
}

/// Contenu de la fenêtre, relatif à son écran, dimensions paires.
pub fn window_area_on(hwnd: isize, monitor: RECT) -> Option<(i32, i32, i32, i32)> {
    let r = content_bounds(hwnd)?;
    let (l, t) = (r.left.max(monitor.left), r.top.max(monitor.top));
    let (w, h) = ((r.right.min(monitor.right) - l) & !1, (r.bottom.min(monitor.bottom) - t) & !1);
    (w >= 16 && h >= 16).then_some((l - monitor.left, t - monitor.top, w, h))
}

/// Fenêtres qu'on verrait dans Alt+Tab (visibles, réduites comprises, ni outils ni cachées par Windows), sauf Clippy.
pub fn windows() -> Vec<Window> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowLongW, GetWindowTextW, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_TOOLWINDOW,
    };
    unsafe extern "system" fn push(h: HWND, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(push), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter()
        .filter_map(|h| unsafe {
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            let tool = GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok() || tool || cloaked != 0 {
                return None;
            }
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(h, &mut buf) as usize;
            let title = String::from_utf16_lossy(&buf[..n]);
            let f = describe(h)?;
            (!title.trim().is_empty()).then(|| Window { hwnd: f.hwnd, title, exe: f.exe, minimized: IsIconic(h).as_bool() })
        })
        .collect()
}

/// Aperçu BMP 24 bits, `w` pixels de large : d'une fenêtre (`hwnd` ≠ 0, même cachée derrière une autre)
/// ou d'une zone de l'écran (`area`). Assez léger pour être rafraîchi chaque seconde.
pub fn thumbnail(hwnd: isize, area: RECT, w: i32) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    unsafe {
        let win = HWND(hwnd as *mut _);
        let mut src = area;
        if hwnd != 0 {
            GetWindowRect(win, &mut src).ok()?;
        }
        let (sw, sh) = (src.right - src.left, src.bottom - src.top);
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let h = (w * sh / sw).max(1);
        let screen = GetDC(None);
        let small = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(small, bmp.into());
        SetStretchBltMode(small, HALFTONE);
        let ok = if hwnd != 0 {
            let full = CreateCompatibleDC(Some(screen));
            let fb = CreateCompatibleBitmap(screen, sw, sh);
            let prev = SelectObject(full, fb.into());
            // PW_RENDERFULLCONTENT (2) : marche aussi pour les fenêtres DirectX et Chromium.
            let ok = PrintWindow(win, full, PRINT_WINDOW_FLAGS(2)).as_bool()
                && StretchBlt(small, 0, 0, w, h, Some(full), 0, 0, sw, sh, SRCCOPY).as_bool();
            SelectObject(full, prev);
            let _ = DeleteObject(fb.into());
            let _ = DeleteDC(full);
            ok
        } else {
            StretchBlt(small, 0, 0, w, h, Some(screen), src.left, src.top, sw, sh, SRCCOPY).as_bool()
        };
        SelectObject(small, old);
        let stride = ((w * 3 + 3) & !3) as usize;
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: h, biPlanes: 1, biBitCount: 24, ..Default::default() },
            ..Default::default()
        };
        let mut px = vec![0u8; stride * h as usize];
        let got = ok && GetDIBits(small, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS) == h;
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(small);
        ReleaseDC(None, screen);
        got.then(|| bmp_file(w, h, px))
    }
}

/// Icône d'un programme, en fichier .ico de 128 px (transparence gardée).
pub fn exe_icon(path: &str) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO};
    const W: i32 = 128;
    let mut file = [0u16; 260];
    let wide: Vec<u16> = path.encode_utf16().collect();
    file.get_mut(..wide.len()).filter(|_| wide.len() < 260)?.copy_from_slice(&wide);
    let mut px = vec![0u8; (W * W * 4) as usize];
    unsafe {
        let mut icons = [HICON::default()];
        if PrivateExtractIconsW(&file, 0, W, W, Some(&mut icons), None, 0) != 1 || icons[0].is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let ok = GetIconInfo(icons[0], &mut info).is_ok();
        let _ = DestroyIcon(icons[0]);
        if !ok {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: W, biHeight: W, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let screen = GetDC(None);
        let got = GetDIBits(screen, info.hbmColor, 0, W as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        if got != W {
            return None;
        }
    }
    // Vieille icône sans transparence : elle serait invisible.
    if px.chunks_exact(4).all(|p| p[3] == 0) {
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    let mask = vec![0u8; (W * W / 8) as usize];
    let size = (40 + px.len() + mask.len()) as u32;
    // En-tête .ico (6 octets), une entrée (16), BITMAPINFOHEADER (40, hauteur doublée pour le masque), pixels, masque.
    let mut out = vec![0, 0, 1, 0, 1, 0, W as u8, W as u8, 0, 0, 1, 0, 32, 0];
    for n in [size, 22, 40, W as u32, 2 * W as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(n.to_le_bytes());
    }
    out.extend(px);
    out.extend(mask);
    Some(out)
}

/// Fichier BMP : en-tête (14 octets) + BITMAPINFOHEADER (40 octets) + pixels BGR de bas en haut.
fn bmp_file(w: i32, h: i32, px: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(54 + px.len());
    out.extend(b"BM");
    out.extend(((54 + px.len()) as u32).to_le_bytes());
    out.extend([0u8; 4]);
    out.extend(54u32.to_le_bytes());
    out.extend(40u32.to_le_bytes());
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.extend([0u8; 24]);
    out.extend(px);
    out
}

#[derive(Clone, Copy)]
pub enum Sound {
    Start,
    Stop,
    Mark,
    Error,
}

/// Fabriqués par `outils/sons/sons.py`.
fn wav(s: Sound) -> &'static [u8] {
    match s {
        Sound::Start => include_bytes!("../../outils/sons/bebe/debut.wav"),
        Sound::Stop => include_bytes!("../../outils/sons/bebe/fin.wav"),
        Sound::Mark => include_bytes!("../../outils/sons/bebe/repere.wav"),
        Sound::Error => include_bytes!("../../outils/sons/bebe/erreur.wav"),
    }
}

/// Le son au volume demandé (0 à 100). Au carré : l'oreille entend une course régulière ; 100 = +12 dB.
fn at_volume(s: Sound, volume: u32) -> Vec<u8> {
    let gain = (volume as f32 / 50.0).powi(2);
    let (head, pcm) = wav(s).split_at(44);
    let mut out = head.to_vec();
    out.extend(pcm.chunks_exact(2).flat_map(|b| ((i16::from_le_bytes([b[0], b[1]]) as f32 * gain) as i16).to_le_bytes()));
    out
}

pub fn play(s: Sound, volume: u32) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    // Lecture asynchrone depuis la mémoire : le tampon doit survivre à la lecture, d'où l'arrêt du son en cours avant de le remplacer.
    static PLAYING: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(vec![]);
    let mut buf = PLAYING.lock().unwrap();
    unsafe {
        let _ = PlaySoundW(None, None, SND_NODEFAULT);
        *buf = at_volume(s, volume);
        let _ = PlaySoundW(windows::core::PCWSTR(buf.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

/// "Ctrl+Shift+F8" -> (modificateurs, code de touche virtuelle)
pub fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk = None;
    for part in s.split('+').map(|p| p.trim().to_uppercase()) {
        match part.as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
            "ALT" => mods |= MOD_ALT,
            "SHIFT" | "MAJ" => mods |= MOD_SHIFT,
            "WIN" => mods |= MOD_WIN,
            k if k.len() == 4 && k.starts_with("NUM") => vk = Some(0x60 + k[3..].parse::<u32>().ok()?), // pavé num (Verr Num actif)
            "SOURIS3" => vk = Some(MOUSE[0] as u32), // molette
            "SOURIS4" => vk = Some(MOUSE[1] as u32),
            "SOURIS5" => vk = Some(MOUSE[2] as u32),
            k if k.len() > 1 && k.starts_with('F') => {
                let n: u32 = k[1..].parse().ok().filter(|n| (1..=24).contains(n))?;
                vk = Some(0x6F + n);
            }
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => vk = Some(k.as_bytes()[0] as u32),
            _ => return None,
        }
    }
    Some((mods, vk?))
}

pub const HOTKEY_MARKER: i32 = 1;
pub const HOTKEY_CLIP: i32 = 2;
pub const HOTKEY_RECORD: i32 = 3;
pub const HOTKEY_CLIP_END: i32 = 4;
pub const HOTKEY_MENU: i32 = 5;
pub const HOTKEY_SHOT: i32 = 6;

/// Molette et boutons latéraux (VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2).
const MOUSE: [i32; 3] = [4, 5, 6];
/// Raccourcis à la souris (id, modificateurs, bouton), surveillés par `mouse_loop`.
static MOUSE_KEYS: std::sync::Mutex<Vec<(i32, u32, i32)>> = std::sync::Mutex::new(vec![]);

/// Windows n'a pas de raccourci global pour la souris : on lit ses boutons, seulement si l'un d'eux sert.
/// Pas de « hook » : il passerait sur chaque mouvement de souris, donc dans le jeu.
fn mouse_loop(thread_id: u32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
    let mut was = [true; 3];
    loop {
        let keys = MOUSE_KEYS.lock().unwrap().clone();
        if keys.is_empty() {
            was = [true; 3];
            std::thread::sleep(std::time::Duration::from_millis(500));
            continue;
        }
        let mods = [(0x11, MOD_CONTROL), (0x12, MOD_ALT), (0x10, MOD_SHIFT), (0x5B, MOD_WIN)].iter().filter(|(vk, _)| down(*vk)).fold(0, |a, (_, m)| a | m.0);
        for (vk, was) in MOUSE.into_iter().zip(&mut was) {
            // Bit de poids faible : appuyé puis relâché entre deux lectures.
            let now = unsafe { GetAsyncKeyState(vk) } as u16 & 0x8001 != 0;
            if now && !*was {
                for k in keys.iter().filter(|k| k.2 == vk && k.1 == mods) {
                    let _ = unsafe { PostThreadMessageW(thread_id, WM_HOTKEY, WPARAM(k.0 as usize), LPARAM(0)) };
                }
            }
            *was = now;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Fil des raccourcis globaux, relus à chaque WM_APP. `taken` reçoit ceux que Windows refuse (déjà pris par un autre logiciel).
pub fn hotkey_loop(keys: impl Fn() -> [String; 6], on_hotkey: impl Fn(i32), taken: impl Fn(Vec<String>), thread_id: &std::sync::atomic::AtomicU32) {
    unsafe {
        thread_id.store(GetCurrentThreadId(), std::sync::atomic::Ordering::SeqCst);
        let register = || {
            let ids = [HOTKEY_MARKER, HOTKEY_CLIP, HOTKEY_RECORD, HOTKEY_CLIP_END, HOTKEY_MENU, HOTKEY_SHOT];
            // Tous rendus d'abord : deux touches échangées entre elles se gêneraient.
            for id in ids {
                let _ = UnregisterHotKey(None, id);
            }
            let mut mouse: Vec<(i32, u32, i32)> = vec![];
            let mut ok = |id, k: &str| {
                parse_hotkey(k).is_some_and(|(m, vk)| {
                    let (mods, vk) = (m.0 & !MOD_NOREPEAT.0, vk as i32);
                    if !MOUSE.contains(&vk) {
                        return RegisterHotKey(None, id, m, vk as u32).is_ok();
                    }
                    let free = !mouse.iter().any(|k| (k.1, k.2) == (mods, vk));
                    if free {
                        mouse.push((id, mods, vk));
                    }
                    free
                })
            };
            let refused = ids.into_iter().zip(keys()).filter(|(id, k)| !k.is_empty() && !ok(*id, k)).map(|(_, k)| k).collect();
            *MOUSE_KEYS.lock().unwrap() = mouse;
            taken(refused);
        };
        register();
        let me = GetCurrentThreadId();
        std::thread::spawn(move || mouse_loop(me));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            match msg.message {
                WM_HOTKEY => on_hotkey(msg.wParam.0 as i32),
                WM_APP => register(),
                _ => {}
            }
        }
    }
}

pub fn reload_hotkeys(thread_id: u32) {
    unsafe {
        let _ = PostThreadMessageW(thread_id, WM_APP, WPARAM(0), LPARAM(0));
    }
}

/// Octets libres sur le disque de ce dossier (None : dossier injoignable).
pub fn free_space(dir: &std::path::Path) -> Option<u64> {
    let mut free = 0;
    let dir = windows::core::HSTRING::from(dir);
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&dir, Some(&mut free), None, None) }.ok().map(|_| free)
}

/// Horodatage local "2026-12-16 21-04-33" pour les noms de fichiers.
pub fn local_stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Tauri ne change que la petite icône (titre) : la barre des tâches prend la grande, on y met la même.
pub fn big_icon_from_small(hwnd: isize) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, ICON_BIG, ICON_SMALL, WM_GETICON, WM_SETICON};
    let h = HWND(hwnd as *mut _);
    unsafe {
        let icon = SendMessageW(h, WM_GETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(0)));
        SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("F8").unwrap().1, 0x77);
        let (m, vk) = parse_hotkey("Ctrl+Shift+K").unwrap();
        assert_eq!(vk, 'K' as u32);
        assert_eq!(m, MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT);
        assert!(parse_hotkey("Alt+").is_none());
        assert_eq!(parse_hotkey("Ctrl+Souris4").unwrap(), (MOD_NOREPEAT | MOD_CONTROL, 5));
        assert!(parse_hotkey("Souris1").is_none(), "le clic gauche ne doit jamais être pris");
        assert!(parse_hotkey("F25").is_none());
        assert_eq!(parse_hotkey("Alt+Num2").unwrap(), (MOD_NOREPEAT | MOD_ALT, 0x62));
    }

    #[test]
    fn thumbnails() {
        let s = &screens()[0];
        let b = thumbnail(0, s.rect, 320).expect("aperçu de l'écran");
        assert_eq!(&b[..2], b"BM");
        assert_eq!(u32::from_le_bytes(b[2..6].try_into().unwrap()) as usize, b.len());
        assert_eq!(i32::from_le_bytes(b[18..22].try_into().unwrap()), 320);
        let w = windows().into_iter().find(|w| !w.minimized).expect("une fenêtre ouverte");
        assert!(thumbnail(w.hwnd, RECT::default(), 320).is_some());
    }

    #[test]
    fn icons() {
        let i = exe_icon(r"C:\Windows\explorer.exe").expect("icône de l'Explorateur");
        assert_eq!(i.len(), 22 + 40 + 128 * 128 * 4 + 128 * 128 / 8);
        assert!(i[62..62 + 128 * 128 * 4].chunks_exact(4).any(|p| p[3] == 255));
        assert!(exe_icon(r"C:\rien.exe").is_none());
    }

    #[test]
    fn games_and_tools() {
        for p in [r"D:\SteamLibrary\steamapps\common\PEAK\PEAK.exe", r"C:\Riot Games\League of Legends\Game\League of Legends.exe", r"C:\x\Roblox\Versions\version-1\RobloxPlayerBeta.exe"] {
            assert!(in_game_folder(p) && !not_a_game(p), "{p}");
        }
        for p in [r"C:\Riot Games\League of Legends\LeagueClientUx.exe", r"C:\x\Roblox\Versions\version-1\RobloxStudioBeta.exe", r"C:\x\Epic Games\Launcher\EpicGamesLauncher.exe"] {
            assert!(not_a_game(p), "{p}");
        }
        assert!(!in_game_folder(r"C:\Program Files\Notepad++\notepad++.exe"));
    }

    /// Ce que la détection dit de chaque fenêtre ouverte : `cargo test open_windows -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn open_windows() {
        let t = std::time::Instant::now();
        println!("{} jeux connus de Windows, lus en {:?}", windows_games().count(), t.elapsed());
        for w in windows() {
            if let Some(f) = describe(HWND(w.hwnd as *mut _)) {
                println!("{} | plein écran {} | jeu {}", f.exe, f.fullscreen, is_game(&f, &Config::default()));
            }
        }
    }

    #[test]
    fn sources() {
        assert!(!screens().is_empty());
        for w in windows() {
            assert!(w.hwnd != 0 && !w.title.trim().is_empty());
            println!("{} | {} | {}", w.hwnd, w.exe, w.title);
        }
    }

    #[test]
    fn sounds_are_valid_wav() {
        for s in [Sound::Start, Sound::Stop, Sound::Mark, Sound::Error] {
            let w = wav(s);
            assert_eq!(&w[..4], b"RIFF");
            assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
            assert!(w.len() > 44 + 44_100 / 10); // au moins 0,1 s
            assert_eq!(&w[36..40], b"data"); // en-tête de 44 octets, compté par `at_volume`
            assert!(at_volume(s, 50) == w && at_volume(s, 0)[44..].iter().all(|b| *b == 0));
            let peak = |w: &[u8]| w[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap();
            assert!(peak(&at_volume(s, 100)) < 30_000); // pas de saturation
        }
    }

    #[test]
    fn child_descends_from_us() {
        let mut c = std::process::Command::new("cmd").args(["/c", "ping -n 3 127.0.0.1 >nul"]).spawn().unwrap();
        assert!(super::descends_from(c.id(), std::process::id()));
        assert!(!super::descends_from(std::process::id(), c.id()));
        let _ = c.kill();
    }
}
