//! Lien public vers un clip : envoi sur catbox.moe, avec le compte de l'utilisateur pour pouvoir le retirer ensuite.
use crate::config::Config;
use crate::media::{self, edit_meta, read_meta};
use crate::recorder::NO_WINDOW;
use std::io::{BufRead, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

const API: &str = "https://catbox.moe/user/api.php";
const FILES: &str = "https://files.catbox.moe/";
/// Limite de Catbox par fichier.
const MAX_BYTES: u64 = 200_000_000;

/// Lien du clip, mis en ligne au besoin, et copié dans le presse-papiers. `progress` reçoit le pourcentage envoyé.
pub fn share(cfg: &Config, path: &Path, progress: &dyn Fn(u32)) -> Result<String, String> {
    let url = publish(cfg, path, API, progress)?;
    media::copy_text_to_clipboard(&url);
    Ok(url)
}

/// Retire le clip d'Internet.
pub fn unshare(cfg: &Config, path: &Path) -> Result<(), String> {
    let url = read_meta(path).link;
    if !url.is_empty() {
        delete(cfg, &url, API)?;
        edit_meta(path, |m| m.link.clear());
    }
    Ok(())
}

fn publish(cfg: &Config, path: &Path, api: &str, progress: &dyn Fn(u32)) -> Result<String, String> {
    // Un envoi à la fois : un deuxième clic sur le même clip attend, puis retrouve le lien du premier.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let known = read_meta(path).link;
    if !known.is_empty() {
        return Ok(known);
    }
    let dir = media::share_dir()?;
    let tmp = dir.join(format!("lien-{}.mp4", std::process::id()));
    let sent = media::public_copy(cfg, path, &tmp).and_then(|_| {
        let size = std::fs::metadata(&tmp).map_err(|e| e.to_string())?.len();
        if size > MAX_BYTES {
            return Err(format!("Clip trop lourd pour Catbox : {} Mo, 200 au maximum", size.div_ceil(1_000_000)));
        }
        post(cfg, api, &[("reqtype", "fileupload")], Some(&tmp), progress)
    });
    let _ = std::fs::remove_file(&tmp);
    let url = sent?;
    if !url.starts_with(FILES) {
        return Err(format!("Catbox a refusé le clip : {}", short(&url)));
    }
    if !path.exists() {
        // Sans sa fiche, le lien serait perdu et le clip resterait en ligne.
        delete(cfg, &url, api)?;
        return Err("Clip renommé ou supprimé pendant l'envoi".into());
    }
    edit_meta(path, |m| m.link = url.clone());
    Ok(url)
}

fn delete(cfg: &Config, url: &str, api: &str) -> Result<(), String> {
    let name = url.strip_prefix(FILES).ok_or("Lien inconnu")?;
    let res = post(cfg, api, &[("reqtype", "deletefiles"), ("files", name)], None, &|_| ());
    if res.as_ref().is_ok_and(|r| r.to_lowercase().contains("success")) || gone(url) {
        return Ok(());
    }
    Err(format!("Toujours en ligne : {}", short(&res.unwrap_or_else(|e| e))))
}

/// Le fichier n'est-il déjà plus en ligne (retiré depuis le site, par exemple) ?
fn gone(url: &str) -> bool {
    let out = curl().args(["-sI", "--max-time", "20", "-o", "NUL", "-w", "%{http_code}", url]).output();
    out.is_ok_and(|o| o.stdout == b"404")
}

fn curl() -> Command {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut c = Command::new(format!(r"{root}\System32\curl.exe"));
    c.creation_flags(NO_WINDOW);
    c
}

/// Envoie un formulaire à Catbox et rend sa réponse. La clé passe par l'entrée standard : les arguments d'un programme sont visibles des autres.
fn post(cfg: &Config, api: &str, fields: &[(&str, &str)], file: Option<&Path>, progress: &dyn Fn(u32)) -> Result<String, String> {
    let key = &cfg.catbox_key;
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Clé Catbox absente ou incorrecte (Réglages, Système)".into());
    }
    let mut c = curl();
    // Pas de durée maximale, seulement l'arrêt d'un envoi bloqué : une connexion lente doit finir.
    c.args(["-#", "--connect-timeout", "20", "--speed-limit", "1", "--speed-time", "120", "--config", "-"]);
    for (k, v) in fields {
        c.args(["--form-string", &format!("{k}={v}")]);
    }
    if let Some(f) = file {
        // Nom relatif : rien à échapper.
        c.current_dir(f.parent().unwrap_or(Path::new(".")));
        c.args(["-F", &format!("fileToUpload=@{};filename=clip.mp4", f.file_name().unwrap_or_default().to_string_lossy())]);
    }
    let mut p = c.arg(api).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let wrote = p.stdin.take().unwrap().write_all(format!("form-string = \"userhash={key}\"\n").as_bytes());
    // « -# » redessine sa barre sur la même ligne : des morceaux séparés par \r, finis par « 45.9% », puis l'erreur s'il y en a une.
    let (mut err, mut last, mut part) = (String::new(), 0, vec![]);
    let mut bar = std::io::BufReader::new(p.stderr.take().unwrap());
    while bar.read_until(b'\r', &mut part).is_ok_and(|n| n > 0) {
        let text = String::from_utf8_lossy(&part).into_owned();
        if let Some(pct) = percent(&text).filter(|&p| p > last) {
            last = pct;
            progress(pct);
        } else if let Some(i) = text.find("curl: ") {
            err = text[i..].to_string();
        }
        part.clear();
    }
    let out = p.wait_with_output().map_err(|e| e.to_string())?;
    wrote.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("Catbox injoignable : {}", short(&err)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn percent(bar: &str) -> Option<u32> {
    let n = bar.trim().strip_suffix('%')?;
    n.rsplit(['#', ' ']).next()?.parse::<f64>().ok().map(|p| p as u32)
}

/// Une page d'erreur entière ne tient pas dans un message.
fn short(s: &str) -> String {
    s.trim().chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// Faux Catbox : répond `answer` à une requête et rend ce qu'il a reçu.
    fn server(answer: &'static str) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}/", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_millis(1500))).unwrap();
            let (mut got, mut buf) = (vec![], [0; 65536]);
            while let Ok(n) = s.read(&mut buf) {
                if n == 0 { break; }
                got.extend(&buf[..n]);
            }
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            got
        });
        (api, t)
    }

    #[test]
    fn curl_bar() {
        assert_eq!(percent("#####      45.9%\r"), Some(45));
        assert_eq!(percent("######### 100.0%\r"), Some(100));
        assert_eq!(percent("#=#=#      \r"), None);
    }

    /// Demande ffmpeg : cargo test link_roundtrip -- --ignored
    #[test]
    #[ignore]
    fn link_roundtrip() {
        let root = std::env::temp_dir().join(format!("clippy-lien-{}", std::process::id()));
        let cfg = Config { videos_dir: root.to_string_lossy().into(), catbox_key: "abc123".into(), ..Default::default() }.normalized();
        let clip = cfg.clips_dir().join("Mon clip é.mp4");
        let mut c = media::ffmpeg(&cfg);
        c.args(["-f", "lavfi", "-i", "testsrc=s=320x240:d=1", "-f", "lavfi", "-i", "sine=d=1", "-map", "0", "-map", "1", "-map", "1", "-metadata", "title=secret"]).arg(&clip);
        assert!(c.status().unwrap().success());

        // Refusé : rien n'est retenu.
        let (api, t) = server("Non");
        assert!(publish(&cfg, &clip, &api, &|_| ()).unwrap_err().contains("Non"));
        t.join().unwrap();
        assert!(read_meta(&clip).link.is_empty());

        let (api, t) = server("https://files.catbox.moe/abc.mp4");
        let seen = std::cell::Cell::new(0);
        assert_eq!(publish(&cfg, &clip, &api, &|p| seen.set(p)).unwrap(), "https://files.catbox.moe/abc.mp4");
        assert_eq!(seen.get(), 100);
        let got = t.join().unwrap();
        let has = |s: &str| got.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(has("name=\"userhash\"") && has("abc123") && has("filename=\"clip.mp4\""));
        assert!(!has("Mon clip") && !has("secret"), "ni nom ni titre du clip");
        assert_eq!(got.windows(4).filter(|w| w == b"trak").count(), 2, "image et mélange, sans les pistes à part");
        // Déjà en ligne : même lien, sans rien envoyer.
        assert!(publish(&cfg, &clip, "http://127.0.0.1:1/", &|_| ()).is_ok());

        let (api, t) = server("Files successfully deleted.");
        delete(&cfg, "https://files.catbox.moe/abc.mp4", &api).unwrap();
        let got = String::from_utf8_lossy(&t.join().unwrap()).into_owned();
        assert!(got.contains("deletefiles") && got.contains("abc.mp4"));

        let no_key = Config { catbox_key: String::new(), ..cfg.clone() };
        assert!(post(&no_key, &api, &[], None, &|_| ()).unwrap_err().contains("Clé"));
        assert!(post(&cfg, "http://127.0.0.1:1/", &[], None, &|_| ()).unwrap_err().contains("connect"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
