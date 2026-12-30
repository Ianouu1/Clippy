//! Morts dans GTA 6, cherchées dans la vidéo une fois la partie finie : l'écran vire au rouge, « MORT » ou « MORTE » en blanc
//! au centre. Lire l'écran en plus pendant le jeu coûterait trop de FPS sur une télé 4K ; ici, rien pendant la partie.
use crate::config::Config;
use crate::media;
use crate::recorder::NO_WINDOW;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Stdio;

pub const EXES: [&str; 2] = ["vodka.exe", "tequila.exe"];
const W: usize = 320;
const H: usize = 180;
/// Secondes entre deux images lues : l'écart des images clés de Clippy, les seules décodées. L'écran de mort dure plus de 3 s.
const STEP: usize = 2;

/// Moments des morts, en secondes. Environ 5 s de calcul pour 25 min de vidéo.
pub fn deaths(cfg: &Config, video: &Path) -> Vec<f64> {
    let mut c = media::ffmpeg(cfg);
    c.args(["-skip_frame", "nokey", "-i"]).arg(video);
    c.args(["-an", "-vf", &format!("fps=1/{STEP}:eof_action=pass,scale={W}:{H}"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
    let Ok(mut child) = c.stdout(Stdio::piped()).creation_flags(NO_WINDOW | 0x4000).spawn() else { return vec![] };
    let mut pipe = child.stdout.take().unwrap();
    let (mut img, mut list, mut last) = (vec![0; W * H * 3], vec![], None::<usize>);
    let mut i = 0;
    while pipe.read_exact(&mut img).is_ok() {
        if dead(&img) {
            // Un même écran de mort couvre plusieurs images ; le personnage est tombé juste avant.
            if last.is_none_or(|l| i - l > 3) {
                list.push(((i * STEP) as f64 - 2.0).max(0.0));
            }
            last = Some(i);
        }
        i += 1;
    }
    let _ = child.wait();
    list
}

fn dead(img: &[u8]) -> bool {
    let px = |x: usize, y: usize| {
        let i = (y * W + x) * 3;
        [img[i] as u32, img[i + 1] as u32, img[i + 2] as u32]
    };
    // Part de blanc dans des lignes, sur la largeur commune à « MORT » et « MORTE ».
    let white = |rows: std::ops::Range<usize>| {
        let all = rows.len() * 76;
        rows.flat_map(|y| (122..198).map(move |x| px(x, y))).filter(|p| p.iter().all(|&v| v > 190)).count() as f64 / all as f64
    };
    // Le mot, toujours à la même place, en remplit 76 à 83 % (mesuré) ; rien de blanc juste au-dessus ni au-dessous.
    if !(0.65..0.92).contains(&white(80..98)) || white(68..76) > 0.15 || white(102..110) > 0.15 {
        return false;
    }
    // Tout le reste est rouge ou noir.
    let mut sum = [0; 3];
    for p in (0..H).step_by(2).flat_map(|y| (0..W).step_by(2).map(move |x| px(x, y))).filter(|p| p.iter().any(|&v| v < 150)) {
        (0..3).for_each(|c| sum[c] += p[c]);
    }
    let [r, g, b] = sum;
    r > 5 * (W * H / 4) as u32 && g * 2 < r && b * 5 < r * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn death_screen() {
        let draw = |back: [u8; 3], from: usize, to: usize| {
            let mut img = back.repeat(W * H);
            for y in 79..99 {
                for x in (from..to).filter(|x| x % 10 < 7) {
                    img[(y * W + x) * 3..][..3].fill(250);
                }
            }
            img
        };
        assert!(dead(&draw([90, 15, 25], 115, 205)), "MORTE");
        assert!(dead(&draw([40, 4, 10], 122, 198)), "MORT, de nuit");
        assert!(!dead(&draw([90, 80, 70], 115, 205)), "titre sur une image normale");
        assert!(!dead(&draw([90, 15, 25], 115, 116)), "blessé : du rouge, pas de mot");
        assert!(!dead(&draw([90, 15, 25], 90, 160)), "mot pas centré");
    }

    /// `CLIPPY_GTA=dossier cargo test real_gta -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_gta() {
        let cfg = Config::load();
        let files = std::fs::read_dir(std::env::var("CLIPPY_GTA").unwrap()).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file());
        for p in files {
            let t = std::time::Instant::now();
            println!("{} : {:?} ({:.0?})", p.file_name().unwrap().to_string_lossy(), deaths(&cfg, &p), t.elapsed());
        }
    }
}
