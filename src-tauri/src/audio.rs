//! Son : une capture WASAPI par source (PC entier, jeu, Discord, micro, puis chaque appli qui se met
//! à jouer du son), envoyées à ffmpeg en un seul flux multicanal (une piste stéréo par source) calé sur l'horloge.
use std::collections::VecDeque;
use std::io::Write;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wasapi::{initialize_mta, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

pub const RATE: usize = 48000;
/// Ordre des pistes dans le fichier. La 0 (tout + micro) est celle que lisent tous les lecteurs.
pub const TRACKS: [&str; 4] = ["Tout", "Jeu", "Discord", "Micro"];
/// Pistes réservées aux autres applis (Chrome, Spotify…), attribuées quand elles se mettent à jouer.
/// shortcut: au-delà de 4 applis, les suivantes restent seulement dans "Tout".
pub const APPS: usize = 4;
pub const SLOTS: usize = TRACKS.len() + APPS;
pub const CHANNELS: usize = SLOTS * 2;

/// Noms des pistes au départ : celles des applis restent vides tant qu'aucune n'est attribuée.
pub fn base_labels() -> Vec<String> {
    let mut l: Vec<String> = TRACKS.map(String::from).to_vec();
    l.resize(SLOTS, String::new());
    l
}

type Buf = Arc<Mutex<VecDeque<f32>>>;
/// (piste, file) : une file par capture. Deux process d'une même appli partagent la piste, mélangés et jamais mis bout à bout.
type Bufs = Arc<Mutex<Vec<(usize, Buf)>>>;

enum Source {
    System,
    App(u32),
    Mic(String),
}

/// Capture une source en stéréo 48 kHz f32 dans `buf`. Une erreur ne coupe jamais l'enregistrement.
fn capture(src: Source, buf: Buf, stop: Arc<AtomicBool>) {
    let run = || -> Result<(), Box<dyn std::error::Error>> {
        let _ = initialize_mta();
        let fmt = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
        let mut client = match &src {
            Source::System => DeviceEnumerator::new()?.get_default_device(Direction::Render)?.get_iaudioclient()?,
            Source::App(pid) => AudioClient::new_application_loopback_client(*pid, true)?,
            Source::Mic(name) => {
                let e = DeviceEnumerator::new()?;
                let named = (name != "default")
                    .then(|| e.get_device_collection(Direction::Capture).ok())
                    .flatten()
                    .and_then(|c| c.into_iter().flatten().find(|d| d.get_friendlyname().ok().as_deref() == Some(name.as_str())));
                match named {
                    Some(d) => d,
                    None => e.get_default_device(Direction::Capture)?,
                }
                .get_iaudioclient()?
            }
        };
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
        client.initialize_client(&fmt, Direction::Capture, mode, None)?;
        let event = client.set_get_eventhandle()?;
        let cap = client.get_audiocaptureclient()?;
        client.start_stream()?;
        let mut raw: VecDeque<u8> = VecDeque::new();
        while !stop.load(Ordering::Relaxed) {
            if event.wait_for_event(200).is_err() {
                continue; // rien ne joue
            }
            while cap.get_next_packet_size()?.unwrap_or(0) > 0 {
                cap.read_from_device_to_deque(&mut raw)?;
            }
            let n = raw.len() / 4 * 4;
            let mut b = buf.lock().unwrap();
            let bytes: Vec<u8> = raw.drain(..n).collect();
            b.extend(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
            let max = RATE * 2 * 2; // 2 s : au-delà, la sortie ne suit plus, on jette
            if b.len() > max {
                let excess = b.len() - max;
                b.drain(..excess);
            }
        }
        let _ = client.stop_stream();
        Ok(())
    };
    // Échec (appli pas encore prête, casque débranché, périphérique changé) : on réessaie tant que ça enregistre.
    while !stop.load(Ordering::Relaxed) {
        if let Err(e) = run() {
            eprintln!("capture audio : {e}");
        }
        for _ in 0..25 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

pub struct Audio {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
    /// Nom de chaque piste ; celles des applis se remplissent au fil de la session.
    pub labels: Arc<Mutex<Vec<String>>>,
    /// Niveau de chaque piste par dixième de seconde (`media::level`), pour l'onde de l'éditeur sans relire la vidéo.
    pub levels: Levels,
}

pub type Levels = Arc<Mutex<Vec<Vec<u8>>>>;

impl Audio {
    /// `t0` est fixé quand ffmpeg commence à lire le son, c.-à-d. au début de la vidéo : sert aux marqueurs.
    pub fn start(out: ChildStdin, game_pid: Option<u32>, discord_pid: Option<u32>, mic: &str, t0: Arc<OnceLock<Instant>>) -> Audio {
        let stop = Arc::new(AtomicBool::new(false));
        let bufs = Bufs::default();
        let labels = Arc::new(Mutex::new(base_labels()));
        let mut threads = vec![];
        let sources = [
            Some(Source::System),
            game_pid.map(Source::App),
            discord_pid.map(Source::App),
            (!mic.is_empty()).then(|| Source::Mic(mic.to_string())),
        ];
        for (i, src) in sources.into_iter().enumerate() {
            if let Some(src) = src {
                let (b, s) = (Buf::default(), stop.clone());
                bufs.lock().unwrap().push((i, b.clone()));
                threads.push(std::thread::spawn(move || capture(src, b, s)));
            }
        }
        let skip: Vec<u32> = [game_pid, discord_pid, Some(std::process::id())].into_iter().flatten().collect();
        let (b, s, l) = (bufs.clone(), stop.clone(), labels.clone());
        threads.push(std::thread::spawn(move || watch_apps(b, l, skip, s)));
        let (s, lv) = (stop.clone(), Levels::default());
        let l = lv.clone();
        threads.push(std::thread::spawn(move || pump(out, bufs, s, t0, l)));
        Audio { stop, threads, labels, levels: lv }
    }

    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        self.threads.into_iter().for_each(|t| drop(t.join()));
    }
}

/// Toutes les 2 s : chaque appli qui joue du son (hors jeu, Discord, Clippy) reçoit sa piste et sa capture.
fn watch_apps(bufs: Bufs, labels: Arc<Mutex<Vec<String>>>, skip: Vec<u32>, stop: Arc<AtomicBool>) {
    let _ = initialize_mta();
    let skip_exe: Vec<String> = skip.iter().filter_map(|&p| crate::win::exe_name(p)).map(|e| e.to_lowercase()).collect();
    let mut seen: Vec<u32> = vec![];
    let mut threads = vec![];
    let mut live: Vec<(u32, usize, Buf, Arc<AtomicBool>)> = vec![];
    while !stop.load(Ordering::Relaxed) {
        // Process fermé : sa capture continuerait d'envoyer du silence.
        live.retain(|(pid, _, buf, end)| {
            let alive = crate::win::process_alive(*pid);
            if !alive {
                end.store(true, Ordering::Relaxed);
                bufs.lock().unwrap().retain(|(_, b)| !Arc::ptr_eq(b, buf));
                seen.retain(|p| p != pid);
            }
            alive
        });
        for pid in playing_pids().unwrap_or_default() {
            if seen.contains(&pid) || skip.contains(&pid) {
                continue;
            }
            seen.push(pid);
            let Some(exe) = crate::win::exe_name(pid) else { continue };
            if skip_exe.contains(&exe.to_lowercase()) {
                continue; // autre process du jeu ou de Discord : déjà sur sa piste
            }
            // Le lecteur de Clippy tourne dans un process WebView2 (« msedgewebview2 ») : l'appeler Clippy.
            let name = if crate::win::descends_from(pid, std::process::id()) { "Clippy".into() } else { app_label(&exe) };
            let mut l = labels.lock().unwrap();
            // Même appli avec un nouveau process (onglet, redémarrage) : même piste.
            let slot = match l[TRACKS.len()..].iter().position(|x| *x == name) {
                Some(i) => i,
                None => match l[TRACKS.len()..].iter().position(|x| x.is_empty()) {
                    Some(i) => {
                        l[TRACKS.len() + i] = name;
                        i
                    }
                    None => continue,
                },
            };
            drop(l);
            let slot = TRACKS.len() + slot;
            // Une capture prend aussi les process enfants : ne pas les compter deux fois.
            if live.iter().any(|(p, k, ..)| *k == slot && crate::win::descends_from(pid, *p)) {
                continue;
            }
            let (b, s) = (Buf::default(), Arc::new(AtomicBool::new(false)));
            bufs.lock().unwrap().push((slot, b.clone()));
            live.push((pid, slot, b.clone(), s.clone()));
            threads.push(std::thread::spawn(move || capture(Source::App(pid), b, s)));
        }
        for _ in 0..10 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    live.iter().for_each(|l| l.3.store(true, Ordering::Relaxed));
    threads.into_iter().for_each(|t| drop(t.join()));
}

/// "chrome.exe" → "Chrome", "msedge.exe" → "Edge".
fn app_label(exe: &str) -> String {
    let stem = exe.rsplit_once('.').map_or(exe, |(a, _)| a);
    match stem.to_lowercase().as_str() {
        "msedge" => "Edge".into(),
        "explorer" => "Windows".into(),
        _ => {
            let mut c = stem.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
    }
}

/// Process qui jouent du son en ce moment sur la sortie par défaut (les sons système, pid 0, sont exclus).
fn playing_pids() -> windows::core::Result<Vec<u32>> {
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{eConsole, eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let mgr: IAudioSessionManager2 = e.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        let list = mgr.GetSessionEnumerator()?;
        let mut pids = vec![];
        for i in 0..list.GetCount()? {
            let c: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
            if c.GetState()? == AudioSessionStateActive {
                pids.extend(c.GetProcessId().ok().filter(|&p| p != 0));
            }
        }
        Ok(pids)
    }
}

/// Un échantillon stéréo de chaque piste : les files d'une même piste s'additionnent.
fn mix(bufs: &mut [(usize, impl std::ops::DerefMut<Target = VecDeque<f32>>)], frame: &mut [f32]) {
    frame.fill(0.0);
    for (t, b) in bufs {
        for c in 0..2 {
            let x = &mut frame[*t * 2 + c];
            *x = (*x + b.pop_front().unwrap_or(0.0)).clamp(-1.0, 1.0);
        }
    }
}

/// Écrit les pistes entrelacées à la cadence de l'horloge : comble les silences, rogne la dérive.
fn pump(mut out: ChildStdin, bufs: Bufs, stop: Arc<AtomicBool>, t0: Arc<OnceLock<Instant>>, levels: Levels) {
    let lag = RATE / 10; // on reste 100 ms derrière le direct pour laisser arriver les paquets
    // Premier bloc : l'écriture bloque tant que ffmpeg n'a pas fini d'ouvrir la capture vidéo.
    let prime = lag;
    let zeros = vec![0u8; prime * CHANNELS * 4];
    if out.write_all(&zeros).is_err() {
        return;
    }
    let start = Instant::now() - Duration::from_millis(100);
    let _ = t0.set(start);
    // Le bloc de silence du début fait juste un dixième de seconde (prime = RATE / 10).
    *levels.lock().unwrap() = vec![vec![0u8]; SLOTS];
    let (mut energy, mut count) = ([0f64; SLOTS], 0usize);
    let mut written = prime;
    let mut frame = vec![0f32; CHANNELS];
    let mut bytes: Vec<u8> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(10));
        let target = (start.elapsed().as_secs_f64() * RATE as f64) as usize;
        // 1 s à la fois : après un long blocage de ffmpeg, rattraper d'un coup prenait des Go de mémoire.
        let n = target.saturating_sub(lag + written).min(RATE);
        if n == 0 {
            continue;
        }
        let now: Vec<(usize, Buf)> = bufs.lock().unwrap().clone();
        let mut locked: Vec<_> = now.iter().map(|(t, b)| (*t, b.lock().unwrap())).collect();
        bytes.clear();
        bytes.reserve(n * CHANNELS * 4);
        for _ in 0..n {
            mix(&mut locked, &mut frame);
            // Piste 0 = son du PC + micro.
            frame[0] = (frame[0] + frame[6]).clamp(-1.0, 1.0);
            frame[1] = (frame[1] + frame[7]).clamp(-1.0, 1.0);
            frame.iter().for_each(|s| bytes.extend_from_slice(&s.to_le_bytes()));
            for (t, e) in energy.iter_mut().enumerate() {
                let m = (frame[t * 2] + frame[t * 2 + 1]) as f64 / 2.0;
                *e += m * m;
            }
            count += 1;
            if count == RATE / 10 {
                let mut lv = levels.lock().unwrap();
                for (t, e) in energy.iter_mut().enumerate() {
                    lv[t].push(crate::media::level(*e / count as f64));
                    *e = 0.0;
                }
                count = 0;
            }
        }
        // Retard accumulé (horloge de la carte son plus rapide) : on garde au plus 100 ms d'avance.
        for (_, b) in locked.iter_mut() {
            if b.len() > lag * 2 * 2 {
                let excess = b.len() - lag * 2;
                b.drain(..excess);
            }
        }
        drop(locked);
        if out.write_all(&bytes).is_err() {
            break;
        }
        written += n;
    }
    // `out` se ferme ici : avec -shortest, ffmpeg finalise proprement.
}

/// Noms des micros (WASAPI) pour les réglages.
pub fn list_mics() -> Vec<String> {
    let _ = initialize_mta();
    DeviceEnumerator::new()
        .and_then(|e| e.get_device_collection(Direction::Capture))
        .map(|c| c.into_iter().flatten().filter_map(|d| d.get_friendlyname().ok()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_app_is_mixed() {
        let (mut a, mut b): (VecDeque<f32>, VecDeque<f32>) = ([0.1; 4].into(), [0.0, 0.0, 0.2, 0.2].into());
        let mut frame = [9.0; 6];
        let mut bufs = [(1, &mut a), (1, &mut b)];
        mix(&mut bufs, &mut frame);
        assert_eq!(frame, [0.0, 0.0, 0.1, 0.1, 0.0, 0.0]);
        mix(&mut bufs, &mut frame);
        assert!((frame[2] - 0.3).abs() < 1e-6 && a.is_empty() && b.is_empty());
    }

    /// Une appli fermée puis rouverte garde un son continu sur sa piste : `cargo test reopened_app -- --ignored --nocapture`
    /// (joue deux sons très faibles, ~12 s).
    #[test]
    #[ignore]
    fn reopened_app() {
        use std::process::{Command, Stdio};
        let dir = std::env::temp_dir().join("clippy-son");
        std::fs::create_dir_all(&dir).unwrap();
        let (wav, raw) = (dir.join("la.wav"), dir.join("pistes.raw"));
        let ff = crate::config::Config::load().ffmpeg;
        assert!(Command::new(&ff).args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=440:r=48000:d=5,volume=0.05"]).arg(&wav).status().unwrap().success());
        let mut enc = Command::new(&ff)
            .args(["-v", "error", "-y", "-f", "f32le", "-ar", "48000", "-ac", &CHANNELS.to_string(), "-i", "pipe:0", "-c", "copy", "-f", "f32le"])
            .arg(&raw)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let audio = Audio::start(enc.stdin.take().unwrap(), None, None, "", Arc::default());
        let play = format!("(New-Object Media.SoundPlayer '{}').PlaySync()", wav.display());
        for _ in 0..2 {
            assert!(Command::new("powershell").args(["-NoProfile", "-Command", &play]).status().unwrap().success());
        }
        let slot = audio.labels.lock().unwrap().iter().position(|l| l == "Clippy").expect("piste absente");
        audio.stop();
        enc.wait().unwrap();
        let x: Vec<f32> = std::fs::read(&raw).unwrap().chunks_exact(4 * CHANNELS).map(|f| f32::from_le_bytes(f[slot * 8..slot * 8 + 4].try_into().unwrap())).collect();
        // Milieu de la 2e lecture : aucun bloc de 5 ms ne doit être muet.
        let end = x.iter().rposition(|v| v.abs() > 1e-3).expect("piste muette");
        let part = &x[end - RATE * 5 / 2..end - RATE / 2];
        let mute = part.chunks(RATE / 200).filter(|c| c.iter().all(|v| v.abs() < 1e-4)).count();
        println!("blocs muets : {mute} sur {}", part.len() / (RATE / 200));
        assert_eq!(mute, 0);
    }
}
