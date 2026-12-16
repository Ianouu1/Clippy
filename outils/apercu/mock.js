const now = Date.now() / 1000;
const mk = (name, game, ago, dur, size, thumb, extra = {}) => ({ path: 'C:/v/' + name + '.mp4', name, game, modified: now - ago, duration: dur, size, thumb, markers: [], tracks: [], ...extra });
const clips = [
  mk('Le saut du toit', 'vodka', 600, 34, 48e6, 't10.jpg', { markers: [3, 9] }),
  mk('Course poursuite', 'vodka', 3000, 41, 61e6, 't20.jpg', { favorite: true }),
  mk('Clip 19-12', 'vodka', 7000, 30, 39e6, 't30.jpg'),
  mk('Braquage raté', 'vodka', 90000, 58, 80e6, 't40.jpg'),
  mk('Drift', 'vodka', 95000, 22, 30e6, 't50.jpg'),
  mk('Sans vignette', 'Valorant', 200000, 18, 20e6, null),
  mk('Ace', 'Valorant', 210000, 26, 33e6, 't2.jpg'),
];
const MODE = location.hash.slice(1);
window.__TAURI__ = {
  core: {
    convertFileSrc: p => p,
    invoke: async (cmd) => ({
      list_media: { clips, sessions: [] },
      status: { recording: MODE !== 'idle', game: 'vodka', since: now - 754, manual: false, paused: null },
      get_config: { markerHotkey: 'F8', clipHotkey: 'Alt+F8', recordHotkey: 'Alt+F9', clipEndHotkey: '', clipMode: 'last', clipBefore: 30, clipAfter: 5, fps: 60, quality: 34, mic: '', whitelist: [], blacklist: [], videosDir: 'C:/Videos/Clippy', maxStorageGb: 150, sessionMaxDays: 14, clipMaxDays: 0, autostart: true, sounds: true, encoder: 'av1_nvenc', ffmpeg: 'ffmpeg', clipPreroll: 10 },
      list_mics: [],
    })[cmd],
  },
  event: { listen: () => {} },
};
if (MODE === 'sel') setTimeout(() => { document.querySelectorAll('.pick')[1].click(); document.querySelectorAll('.pick')[3].click(); }, 300);
if (MODE === 'settings') setTimeout(() => document.querySelector('[data-view=settings]').click(), 300);
