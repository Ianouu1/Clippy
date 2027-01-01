const now = Date.now() / 1000;
const mk = (name, game, ago, dur, size, thumb, extra = {}) => ({ path: 'C:/v/' + name + '.mp4', name, game, modified: now - ago, duration: dur, size, thumb, markers: [], tracks: [], ...extra });
const clips = [
  mk('Le saut du toit', 'vodka', 600, 34, 48e6, 't10.jpg', { markers: [3, 9] }),
  mk('Course poursuite', 'vodka', 3000, 41, 61e6, 't20.jpg', { favorite: true }),
  mk('Clip 19-12', 'vodka', 7000, 30, 39e6, 't30.jpg', { link: 'https://files.catbox.moe/abc.mp4' }),
  mk('Braquage raté', 'vodka', 79000, 58, 80e6, 't40.jpg', { from: [Math.round(now - 80000), 2000, 2058] }),
  mk('Drift', 'vodka', 78000, 22, 30e6, 't50.jpg', { from: [Math.round(now - 80000), 9000, 9022] }),
  mk('Dérapage', 'vodka', 95000, 22, 30e6, 't50.jpg'),
  mk('Sans vignette', 'Valorant', 200000, 18, 20e6, null),
  mk('Ace', 'Valorant', 210000, 26, 33e6, 't2.jpg'),
  // Clips de la session Valorant : un fait dans l'éditeur (from), un instantané pris en jeu (retrouvé par l'heure).
  mk('Le défuse', 'Valorant', 8000, 30, 41e6, 't30.jpg', { from: [now - 9000, 875, 905] }),
  mk('Valorant 2026-12-16 19-45', 'Valorant', 13320 - 2405, 30, 38e6, 't40.jpg'),
];
const sessions = [
  mk('vodka 2026-12-16 21-04', 'vodka', 30, 4354, 14.2e9, 't10.jpg', { markers: [700, 1850, 2290, 3100, 3800], recording: location.hash.slice(1) !== 'idle' }),
  mk('Valorant 2026-12-16 18-40', 'Valorant', 9000, 4320, 5.1e9, 't2.jpg', { markers: [600, 900, 2400, 3900], clipped: [[875, 905]], unclipped: 2, events: [[300, 'kill'], [380, 'death'], [890, 'kill'], [1500, 'assist'], [1620, 'kill'], [1700, 'kill'], [1790, 'death'], [2900, 'kill'], [3300, 'assist'], [3380, 'death'], [4100, 'kill']], tracks: ['Tout', 'Jeu', 'Discord', 'Micro', 'Spotify', '', '', ''] }),
  { ...mk('vodka 2026-12-15 20-15', 'vodka', 80000, 13380, 15.8e9, 't40.jpg', { favorite: true, markers: [1, 2, 3, 4, 5, 6, 7, 8, 9].map(i => i * 1300) }), modified: Math.round(now - 80000) },
  ...['Roblox', 'Écran 1', 'Discord', 'Claude', 'Explorateur'].map((g, i) => mk(g + ' 2026-12-15 16-00', g, 100000 + i, 900, 1e9, 't20.jpg')),
  mk('vodka 2026-12-15 14-02', 'vodka', 110000, 2280, 2.7e9, 't50.jpg'),
];
const trash = [
  { ...mk('Clip raté', 'vodka', 5000, 12, 18e6, 't30.jpg'), path: 'C:/v/Supprimés/Clips/Clip raté.mp4', deleted: now - 3 * 86400 },
  { ...mk('vodka 2026-12-01 20-00', 'vodka', 1400000, 5200, 6.1e9, 't40.jpg'), path: 'C:/v/Supprimés/Sessions/vodka 2026-12-01 20-00.mp4', deleted: now - 26 * 86400 },
];
const MODE = location.hash.slice(1);
window.__TAURI__ = {
  core: {
    // Éditeur : une vraie vidéo si elle existe, pour voir la bande d'images.
    convertFileSrc: p => /^(editor|pistes)/.test(location.hash.slice(1)) ? 'file:///C:/Users/moi/Videos/Clippy/Sessions/TEST.webm' : p,
    invoke: async (cmd, args) => ({
      list_media: { clips, sessions, trash, covers: { vodka: 'jaquette.jpg', Roblox: 'Roblox.ico', Discord: 'Discord.ico', Claude: 'Claude.ico', Explorateur: 'Explorateur.ico' } },
      status: { recording: MODE !== 'idle', game: 'vodka', since: now - 754, manual: false, paused: null },
      get_config: { markerHotkey: 'F8', clipHotkey: 'Alt+F8', recordHotkey: 'Alt+F9', clipEndHotkey: '', shotHotkey: 'Alt+F7', autoClips: true, gameEvents: true, cleanMic: true, menuHotkey: 'F7', clipMode: 'last', clipBefore: 30, clipAfter: 5, fps: 60, quality: 34, mic: '', whitelist: [], blacklist: [], videosDir: 'C:/Videos/Clippy', maxStorageGb: 150, sessionMaxDays: 14, clipMaxDays: 0, autostart: true, sounds: true, soundVolume: 50, overlay: true, encoder: 'av1_nvenc', ffmpeg: 'ffmpeg', catboxKey: 'abc', clipPreroll: 10 },
      list_mics: [],
      list_encoders: ['av1_nvenc', 'h264_nvenc', 'libx264'],
      share_discord: null, share_link: 'https://files.catbox.moe/abc.mp4', unshare_link: null,
      audio_tracks: [],
      track_waves: [[], ...[1, 2, 3, 4].map(k => Array.from({ length: 43540 }, (_, i) => Math.max(0, Math.min(255, 90 + 60 * Math.sin(i / (300 * k)) + 50 * Math.random())) | 0))],
      // Forme d'onde factice : bruit de fond, quelques pics.
      waveform: { peaks: Array.from({ length: 43200 }, (_, i) => Math.min(255, 110 + 50 * Math.sin(i / 700) + 40 * Math.random() + (i % 9000 < 40 ? 90 : 0)) | 0), auto: /Valorant/.test(args?.path) ? [1500, 3300] : [] },
      export_clip: ['C:/v/nouveau.mp4'], set_markers: null, set_favorite: null, reveal: null, rename_media: null,
    })[cmd],
  },
  event: { listen: () => {} },
};
if (MODE === 'sel') setTimeout(() => { document.querySelectorAll('.pick')[1].click(); document.querySelectorAll('.pick')[3].click(); }, 300);
if (MODE === 'settings') setTimeout(() => document.querySelector('[data-view=settings]').click(), 300);
// Pas de vraie vidéo dans l'aperçu : on masque l'erreur de lecture et on montre la vignette.
addEventListener('error', e => e.stopImmediatePropagation(), true);
const [MODE0, OPT] = MODE.split('+');
if (OPT === 'replie') document.addEventListener('DOMContentLoaded', () => document.body.classList.add('replie'));
if (OPT === 'ouvert') document.addEventListener('DOMContentLoaded', () => document.body.classList.add('ouvert'));
const edDel = () => document.getElementById('ed-del').click();
const go = v => document.querySelector(`[data-view=${v}]`).click();
const later = (f, t = 300) => setTimeout(f, t);
const poster = () => later(() => { const v = document.getElementById('video'); v.poster = document.querySelector('.s.on img')?.getAttribute('src') || 't10.jpg'; }, 150);
if (MODE0 === 'sel') later(() => { document.querySelectorAll('.pick')[1].click(); document.querySelectorAll('.pick')[3].click(); });
if (MODE0 === 'settings') later(() => go('settings'));
if (MODE0 === 'son') later(() => { go('settings'); later(() => document.querySelector('[data-sec=s-son]').click()); });
if (MODE0 === 'raccourcis') later(() => { go('settings'); later(() => document.querySelector('[data-sec=s-clip]').click()); });
if (MODE0 === 'stockage') later(() => { go('settings'); later(() => document.getElementById('s-store').scrollIntoView()); });
if (MODE0 === 'sessions') later(() => { go('sessions'); poster(); });
if (MODE0 === 'grille') later(() => { go('sessions'); later(() => document.querySelector('[data-all]').click(), 100); });
const delSes = () => document.getElementById('ed-del').click();
if (MODE0 === 'confirm') later(() => { go('sessions'); later(delSes); });
if (MODE0 === 'confirm2') later(() => { go('sessions'); later(() => { delSes(); later(() => document.querySelector('#modal [value=ok]').click(), 150); }); });
// L'onglet Sessions ouvre la dernière session terminée (Valorant ici) dans l'éditeur.
if (MODE0 === 'session') later(() => go('sessions'));
if (MODE0 === 'session-gardee') later(() => { go('sessions'); later(() => document.querySelectorAll('.s')[2].click(), 100); });
if (MODE0 === 'session-vide') later(() => { go('sessions'); later(() => document.querySelectorAll('.s')[3].click(), 100); });
if (MODE0 === 'session-menu') later(() => { go('sessions'); later(() => { const r = document.querySelectorAll('.s')[1].getBoundingClientRect(); document.querySelectorAll('.s')[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: r.left + 40, clientY: r.top + 20 })); }, 100); });
if (MODE0 === 'favoris') later(() => document.querySelector('[data-fav]').click());
if (MODE0 === 'jeu') later(() => { go('sessions'); later(() => document.querySelector('.game').click(), 100); });
if (MODE0 === 'editor') later(() => { document.querySelector('.card .thumb').click(); poster(); });
if (MODE0 === 'trash') later(() => document.getElementById('to-trash').click());
if (MODE0 === 'purge') later(() => { document.getElementById('to-trash').click(); later(() => document.querySelector('#trash-grid [data-act=delete]').click(), 100); });
// Pistes séparées : session à 4 sources ouverte depuis le volet ; pistes2 = dépliées.
if (MODE0 === 'pistes' || MODE0 === 'pistes2') { localStorage.split = MODE0 === 'pistes2' ? '1' : '0'; later(() => { go('sessions'); later(() => { document.querySelectorAll('#sessions .thumb, .card .thumb')[1]?.click(); }, 100); }); }
// Le retour depuis une session montre la grille.
if (MODE0 === 'session-retour') later(() => { go('sessions'); later(() => document.getElementById('ed-back').click(), 300); });
if (MODE0 === 'sel-bas') later(() => { document.querySelectorAll('.pick')[1].click(); document.querySelectorAll('.pick')[3].click(); document.getElementById('list').scrollTop = 1e6; });
// Bouton Lien : envoi fini sur la 1re carte ; systeme = onglet Système ; lien-menu = menu d'un clip en ligne.
if (MODE0 === 'lien') later(() => document.querySelector('[data-act=link]').click());
if (MODE0 === 'envoi') later(() => { linkProgress(clips[0].path, 62); });
if (MODE0 === 'lien-menu') later(() => { clips[0].link = 'https://files.catbox.moe/abc.mp4'; document.querySelector('[data-act=more]').click(); });
if (MODE0 === 'systeme') later(() => { go('settings'); later(() => document.querySelector('[data-sec=s-sys]').click()); });
