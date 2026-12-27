//! Jaquettes : une image par jeu dans `Clippy\Jaquettes` (`<jeu>.jpg`, `.png` ou `.webp`), à remplacer soi-même au besoin.
//! Celle d'un jeu Steam est copiée depuis la bibliothèque Steam du PC : rien n'est téléchargé, et elle reste si le jeu est désinstallé.
//! À défaut, l'icône du programme (`<jeu>.ico`), prise au début d'un enregistrement.
use crate::{config::Config, recorder::game_name, win};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn find<'a>(cfg: &Config, games: impl Iterator<Item = &'a str>) -> HashMap<String, PathBuf> {
    let dir = cfg.covers_dir();
    let mut known: Option<Vec<String>> = None; // lue seulement s'il manque une jaquette
    let games: HashSet<&str> = games.collect();
    games
        .into_iter()
        .filter_map(|g| {
            let saved = ["jpg", "png", "webp", "ico"].iter().map(|e| dir.join(format!("{g}.{e}"))).find(|p| p.is_file());
            let cover = saved.or_else(|| {
                let steam = win::steam_dir()?;
                let known = known.get_or_insert_with(|| win::windows_games().collect());
                let exe = known.iter().find(|p| p.rsplit('\\').next().is_some_and(|f| game_name(f) == g)).cloned().or_else(|| steam_exe(&steam, g))?;
                let to = dir.join(format!("{g}.jpg"));
                std::fs::create_dir_all(&dir).ok()?;
                std::fs::copy(steam_cover(&steam, &exe)?, &to).ok()?;
                Some(to)
            })?;
            Some((g.to_string(), cover))
        })
        .collect()
}

/// Garde l'icône du programme filmé s'il n'a pas de jaquette.
pub fn keep_icon(cfg: &Config, game: &str, pid: u32) {
    if find(cfg, std::iter::once(game)).is_empty() {
        if let Some(ico) = win::exe_path(pid).and_then(|p| win::exe_icon(&p)) {
            let _ = std::fs::create_dir_all(cfg.covers_dir());
            let _ = crate::config::write_atomic(&cfg.covers_dir().join(format!("{game}.ico")), &ico);
        }
    }
}

/// Dossiers où Steam installe des jeux (un par disque).
pub fn steam_libraries(steam: &Path) -> Vec<PathBuf> {
    let vdf = std::fs::read_to_string(steam.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
    vdf.lines().filter_map(|l| l.trim().strip_prefix("\"path\"")).map(|p| p.trim().trim_matches('"').replace(r"\\", r"\").into()).collect()
}

/// Jeu Steam absent de la liste de Windows : `<jeu>.exe` à la racine d'un dossier de jeu, dans chaque bibliothèque Steam.
fn steam_exe(steam: &Path, game: &str) -> Option<String> {
    steam_libraries(steam).into_iter().find_map(|lib| {
        let exe = std::fs::read_dir(lib.join(r"steamapps\common")).ok()?.flatten().map(|d| d.path().join(format!("{game}.exe"))).find(|e| e.is_file())?;
        Some(exe.to_string_lossy().into_owned())
    })
}

/// Le dossier du jeu donne son numéro Steam (`appmanifest_<numéro>.acf`), et le numéro sa jaquette.
fn steam_cover(steam: &Path, exe: &str) -> Option<PathBuf> {
    const COMMON: &str = r"\steamapps\common\";
    let at = exe.to_ascii_lowercase().find(COMMON)?;
    let folder = format!("\"{}\"", exe[at + COMMON.len()..].split('\\').next()?).to_lowercase();
    let id = std::fs::read_dir(format!(r"{}\steamapps", &exe[..at])).ok()?.flatten().find_map(|f| {
        let name = f.file_name().into_string().ok()?;
        let id = name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?;
        let acf = std::fs::read_to_string(f.path()).ok()?.to_lowercase();
        acf.lines().any(|l| l.trim().strip_prefix("\"installdir\"").is_some_and(|v| v.trim() == folder)).then(|| id.to_string())
    })?;
    // Selon l'âge du jeu, l'image est à la racine ou dans un sous-dossier au nom changeant.
    let dir = steam.join(r"appcache\librarycache").join(id);
    let subs = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path());
    std::iter::once(dir.clone()).chain(subs).flat_map(|d| ["library_600x900.jpg", "library_capsule.jpg"].map(|n| d.join(n))).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_cover_and_own_cover() {
        let d = std::env::temp_dir().join(format!("clippy-jaquettes-{}", std::process::id()));
        let (apps, cache) = (d.join("steamapps"), d.join(r"appcache\librarycache\42\abc"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(apps.join("appmanifest_7.acf"), "\t\"installdir\"\t\t\"Jeu 2\"\n").unwrap();
        std::fs::write(apps.join("appmanifest_42.acf"), "\t\"name\"\t\t\"Autre\"\n\t\"installdir\"\t\t\"Jeu\"\n").unwrap();
        std::fs::write(cache.join("library_capsule.jpg"), "x").unwrap();
        let exe = |g: &str| format!(r"{}\SteamApps\common\{g}\bin\x.exe", d.display());
        assert_eq!(steam_cover(&d, &exe("Jeu")), Some(cache.join("library_capsule.jpg")));
        assert_eq!(steam_cover(&d, &exe("Jeu 2")), None); // pas d'image dans Steam
        assert_eq!(steam_cover(&d, r"C:\Games\x.exe"), None);
        std::fs::create_dir_all(apps.join(r"common\Jeu")).unwrap();
        std::fs::write(apps.join(r"common\Jeu\x.exe"), "").unwrap();
        std::fs::write(apps.join("libraryfolders.vdf"), format!("\t\"path\"\t\t\"{}\"\n", d.display().to_string().replace('\\', r"\\"))).unwrap();
        assert_eq!(steam_exe(&d, "x").and_then(|e| steam_cover(&d, &e)), Some(cache.join("library_capsule.jpg")));
        assert_eq!(steam_exe(&d, "y"), None);

        let cfg = Config { videos_dir: d.to_string_lossy().into(), ..Default::default() };
        std::fs::create_dir_all(cfg.covers_dir()).unwrap();
        std::fs::write(cfg.covers_dir().join("v1.2 à moi.png"), "x").unwrap();
        assert_eq!(find(&cfg, ["v1.2 à moi", "inconnu"].into_iter()), HashMap::from([("v1.2 à moi".into(), cfg.covers_dir().join("v1.2 à moi.png"))]));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Jaquettes des vraies sessions et vrais clips, avec les icônes des programmes ouverts : `cargo test real_covers -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_covers() {
        let cfg = Config::load();
        let (s, c) = crate::media::list(&cfg, None);
        let games: HashSet<&str> = s.iter().chain(&c).map(|m| m.game.as_str()).collect();
        for (pid, _, exe) in win::processes() {
            let g = game_name(&exe);
            if games.contains(g.as_str()) {
                keep_icon(&cfg, &g, pid);
            }
        }
        let t = std::time::Instant::now();
        let found = find(&cfg, games.iter().copied());
        println!("{:?}", t.elapsed());
        for g in games {
            println!("{g} : {:?}", found.get(g));
        }
    }
}
