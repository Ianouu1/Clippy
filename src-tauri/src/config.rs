use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub videos_dir: String,
    /// Pose un repère, ne coupe rien. Chaîne vide = désactivé (vaut pour tous les raccourcis).
    pub marker_hotkey: String,
    pub clip_hotkey: String,
    /// Mode début/fin : touche de fin séparée ; vide = la touche de clip fait les deux.
    pub clip_end_hotkey: String,
    pub record_hotkey: String,
    /// Ouvre le menu en jeu.
    pub menu_hotkey: String,
    /// Capture d'écran, même sans enregistrement.
    pub shot_hotkey: String,
    /// Clips automatiques sur les kills (League of Legends, Counter-Strike 2, Valorant).
    pub auto_clips: bool,
    /// Kills, morts et assistances des mêmes jeux, montrés sur la frise.
    pub game_events: bool,
    /// Micro sans bruit d'office dans l'éditeur ; se change vidéo par vidéo.
    pub clean_mic: bool,
    /// "last" : les dernières secondes ; "startstop" : 1er appui = début (avec pré-roll), 2e = fin.
    pub clip_mode: String,
    pub clip_before: f64,
    pub clip_after: f64,
    pub clip_preroll: f64,
    pub fps: u32,
    /// CQ de l'encodeur : plus bas = meilleure qualité, fichiers plus gros.
    pub quality: u32,
    pub mic: String,
    pub max_storage_gb: f64,
    /// Nettoyage automatique : âge maximal en jours (0 = jamais). Les favoris sont gardés.
    pub session_max_days: u32,
    pub clip_max_days: u32,
    pub whitelist: Vec<String>,
    pub blacklist: Vec<String>,
    pub autostart: bool,
    pub sounds: bool,
    /// Volume de ces sons, de 0 à 100 (50 : les fichiers tels quels).
    pub sound_volume: u32,
    /// Bandeau en jeu au début et à la fin d'un enregistrement.
    pub overlay: bool,
    /// « auto » ou un encodeur de `ENCODERS`, essayé en premier.
    pub encoder: String,
    pub ffmpeg: String,
    /// « userhash » du compte catbox.moe, pour les liens des clips.
    pub catbox_key: String,
}

/// Encodeurs proposés dans les Réglages.
pub const ENCODERS: [&str; 7] = ["av1_nvenc", "av1_amf", "vp9_qsv", "h264_nvenc", "h264_amf", "h264_qsv", "libx264"];

impl Config {
    /// Faut-il suivre ce qui se passe dans les jeux (auto.rs) ?
    pub fn follows_games(&self) -> bool {
        self.auto_clips || self.game_events
    }
}

impl Default for Config {
    fn default() -> Self {
        let videos = std::env::var("USERPROFILE").map(|p| format!("{p}\\Videos\\Clippy")).unwrap_or_else(|_| "C:\\Clippy".into());
        Config {
            videos_dir: videos,
            marker_hotkey: "F8".into(),
            clip_hotkey: "Alt+F8".into(),
            clip_end_hotkey: String::new(),
            record_hotkey: "Alt+F9".into(),
            menu_hotkey: "F7".into(),
            shot_hotkey: "Alt+F7".into(),
            auto_clips: true,
            game_events: true,
            clean_mic: false,
            clip_mode: "last".into(),
            clip_before: 30.0,
            clip_after: 5.0,
            clip_preroll: 10.0,
            fps: 60,
            quality: 34,
            mic: String::new(),
            max_storage_gb: 150.0,
            session_max_days: 14,
            clip_max_days: 0,
            whitelist: ["GTA5.exe", "GTA5_Enhanced.exe", "*GTAProcess.exe"].map(String::from).to_vec(),
            blacklist: [
                // navigateurs
                "chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "brave.exe", "vivaldi.exe", "arc.exe", "zen.exe", "librewolf.exe",
                // vidéo / musique
                "vlc.exe", "mpv.exe", "mpc-hc64.exe", "mpc-be64.exe", "PotPlayerMini64.exe", "wmplayer.exe", "Video.UI.exe",
                "Microsoft.Media.Player.exe", "ApplicationFrameHost.exe", "Spotify.exe", "Netflix.exe", "stremio.exe",
                // outils / système
                "explorer.exe", "Discord.exe", "obs64.exe", "Medal.exe", "clippy.exe", "claude.exe", "steamwebhelper.exe",
                "ms-teams.exe", "Zoom.exe", "POWERPNT.EXE", "Code.exe", "Taskmgr.exe", "LockApp.exe", "SearchHost.exe",
                "ShellExperienceHost.exe", "StartMenuExperienceHost.exe", "TextInputHost.exe", "ScreenClippingHost.exe",
                "NVIDIA Overlay.exe", "parsecd.exe",
                // Outils de capture d'écran : leur sélection plein écran ressemble à un jeu.
                "Lightshot.exe", "ShareX.exe", "Greenshot.exe", "SnippingTool.exe",
            ]
            .map(String::from)
            .to_vec(),
            autostart: true,
            sounds: true,
            sound_volume: 50,
            overlay: true,
            encoder: "auto".into(),
            ffmpeg: "ffmpeg".into(),
            catbox_key: String::new(),
        }
    }
}

/// ffmpeg du PATH, sinon des dossiers d'installation courants (winget, scoop, choco, à côté de Clippy) :
/// le PATH vu par Clippy peut dater d'avant l'installation de ffmpeg.
pub fn find_ffmpeg() -> String {
    let env = |k: &str| PathBuf::from(std::env::var(k).unwrap_or_default());
    let mut dirs: Vec<PathBuf> = std::env::var("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([
        env("LOCALAPPDATA").join(r"Microsoft\WinGet\Links"),
        env("USERPROFILE").join(r"scoop\shims"),
        env("ProgramData").join(r"chocolatey\bin"),
        env("ProgramFiles").join(r"ffmpeg\bin"),
        PathBuf::from(r"C:\ffmpeg\bin"),
    ]);
    dirs.extend(std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)));
    dirs.into_iter().map(|d| d.join("ffmpeg.exe")).find(|f| f.is_file()).map_or("ffmpeg".into(), |f| f.to_string_lossy().into_owned())
}

/// L'identifiant de l'appli a changé le 25/12/2026 : le dossier de sa fenêtre suit, sinon l'affichage choisi (format d'export, pistes) repart à zéro.
pub fn keep_window_data() {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        move_window_data(std::path::Path::new(&local));
    }
}

fn move_window_data(local: &std::path::Path) {
    let new = local.join("fr.ianouu.clippy");
    if new.exists() {
        return;
    }
    let old = std::fs::read_dir(local).into_iter().flatten().flatten().map(|e| e.path()).find(|p| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("fr.") && n.ends_with(".clippy"))
    });
    if let Some(old) = old {
        let _ = std::fs::rename(old, new);
    }
}

pub fn data_dir() -> PathBuf {
    let d = PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("Clippy");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Écrit à côté puis remplace d'un coup : une coupure de courant laisse l'ancien fichier entier, jamais la moitié du nouveau.
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let mut f = std::fs::File::create(&tmp)?;
    let res = f.write_all(data).and_then(|_| f.sync_all());
    drop(f);
    let res = res.and_then(|_| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

impl Config {
    pub fn load() -> Config {
        std::fs::read(data_dir().join("config.json")).ok().and_then(|b| serde_json::from_slice::<Config>(&b).ok()).unwrap_or_default().normalized()
    }

    pub fn save(&self) -> std::io::Result<()> {
        write_atomic(&data_dir().join("config.json"), &serde_json::to_vec_pretty(self)?)
    }

    pub fn normalized(mut self) -> Config {
        if self.ffmpeg == "ffmpeg" {
            self.ffmpeg = find_ffmpeg();
        }
        self.clip_before = self.clip_before.clamp(1.0, 600.0);
        self.clip_after = self.clip_after.clamp(0.0, 120.0);
        self.clip_preroll = self.clip_preroll.clamp(0.0, 120.0);
        if self.clip_mode != "startstop" {
            self.clip_mode = "last".into();
        }
        if !ENCODERS.contains(&self.encoder.as_str()) {
            self.encoder = "auto".into();
        }
        self.fps = self.fps.clamp(15, 240);
        self.quality = self.quality.clamp(10, 51);
        self.sound_volume = self.sound_volume.min(100);
        self.max_storage_gb = self.max_storage_gb.max(1.0);
        self.session_max_days = self.session_max_days.min(3650);
        self.clip_max_days = self.clip_max_days.min(3650);
        for l in [&mut self.whitelist, &mut self.blacklist] {
            l.iter_mut().for_each(|s| *s = s.trim().to_string());
            l.retain(|s| !s.is_empty());
        }
        if self.videos_dir.trim().is_empty() {
            self.videos_dir = Config::default().videos_dir;
        }
        self
    }

    pub fn sessions_dir(&self) -> PathBuf {
        let d = PathBuf::from(&self.videos_dir).join("Sessions");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    pub fn clips_dir(&self) -> PathBuf {
        let d = PathBuf::from(&self.videos_dir).join("Clips");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    /// Corbeille de Clippy (« Supprimés récemment ») : Supprimés\Sessions et Supprimés\Clips.
    pub fn trash_dir(&self) -> PathBuf {
        PathBuf::from(&self.videos_dir).join("Supprimés")
    }

    pub fn covers_dir(&self) -> PathBuf {
        PathBuf::from(&self.videos_dir).join("Jaquettes")
    }
}

/// Correspondance insensible à la casse, avec un `*` optionnel en début ou fin.
pub fn matches(pattern: &str, exe: &str) -> bool {
    let (p, e) = (pattern.to_lowercase(), exe.to_lowercase());
    match (p.strip_prefix('*'), p.strip_suffix('*')) {
        (Some(suffix), _) => e.ends_with(suffix),
        (_, Some(prefix)) => e.starts_with(prefix),
        _ => p == e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pattern_matching() {
        assert!(matches("GTA5.exe", "gta5.EXE"));
        assert!(matches("*GTAProcess.exe", "FiveM_b3258_GTAProcess.exe"));
        assert!(matches("FiveM*", "FiveM_b3258_GTAProcess.exe"));
        assert!(!matches("GTA5.exe", "GTA5_Enhanced.exe"));
    }

    #[test]
    fn window_data_follows_identifier() {
        let d = std::env::temp_dir().join(format!("clippy-id-{}", std::process::id()));
        for n in ["fr.ancien.clippy", "fr.ancien.clippy.essai", "Clippy"] {
            std::fs::create_dir_all(d.join(n)).unwrap();
        }
        std::fs::write(d.join(r"fr.ancien.clippy\x"), "1").unwrap();
        move_window_data(&d);
        assert!(d.join(r"fr.ianouu.clippy\x").exists() && !d.join("fr.ancien.clippy").exists());
        std::fs::create_dir_all(d.join("fr.ancien.clippy")).unwrap();
        move_window_data(&d);
        assert!(d.join("fr.ancien.clippy").exists() && d.join("fr.ancien.clippy.essai").exists() && d.join(r"fr.ianouu.clippy\x").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
