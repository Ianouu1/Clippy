// Menu en jeu : l'état arrive de menu.rs à chaque ouverture.
const { invoke } = window.__TAURI__.core;
const $ = s => document.querySelector(s);
let clock = 0, round = 0, opened = 0, leaving = false;
// Le cadre et le fond s'effacent ensemble, puis la fenêtre se cache. `round` : plus d'horloge ni d'aperçus à charger.
function act(action, id = 0) {
  if (leaving) return;
  leaving = true;
  round++;
  clearInterval(clock);
  document.body.className = 'out';
  setTimeout(() => invoke('menu_action', { action, id }), 150);
}

const hms = t => [t / 3600, t / 60 % 60, t % 60].map(n => String(Math.floor(n)).padStart(2, '0')).join(':');

function card(kind, id, name, info, min) {
  const b = document.createElement('button');
  b.className = 'src-card';
  Object.assign(b.dataset, { act: kind, id });
  const shot = document.createElement('span');
  shot.className = 'src-img';
  const pic = document.createElement(min ? 'em' : 'img');
  if (min) pic.textContent = 'Réduite'; else pic.alt = '';
  shot.append(pic);
  const t = document.createElement('b'), i = document.createElement('span');
  t.textContent = t.title = name;
  i.className = 'm';
  i.textContent = info;
  b.append(shot, t, i);
  return b;
}

async function sources(mine) {
  const [screens, wins] = await invoke('list_sources');
  if (mine !== round) return;
  $('#screens').replaceChildren(...screens.map(s => card('screen', s.idx, `Écran ${s.idx + 1}${s.primary ? ' (principal)' : ''}`, `${s.w} × ${s.h}`)));
  $('#windows').replaceChildren(...wins.map(w => card('window', w.hwnd, w.title, w.exe, w.minimized)));
  for (const img of document.querySelectorAll('.src-card img')) {
    const { act: kind, id } = img.closest('button').dataset;
    try {
      const url = URL.createObjectURL(new Blob([await invoke('source_thumb', { kind, id: Number(id) })], { type: 'image/bmp' }));
      img.onload = () => URL.revokeObjectURL(url);
      img.src = url;
    } catch { /* fenêtre fermée entre-temps */ }
    if (mine !== round) return;
  }
}

async function backdrop(mine) {
  const img = new Image();
  img.src = URL.createObjectURL(new Blob([await invoke('menu_backdrop')], { type: 'image/bmp' }));
  // Capture ratée : le voile sombre reste, sans flou.
  const ok = await img.decode().then(() => true, () => false);
  if (mine === round) {
    $('#back').replaceChildren(...ok ? [img] : []);
    $('#back').className = 'in';
  }
  URL.revokeObjectURL(img.src);
}

window.__TAURI__.event.listen('menu', ({ payload: { status, game, markerKey, recordKey, shotKey } }) => {
  opened = Date.now();
  const mine = ++round, on = status.recording;
  leaving = false;
  document.activeElement.blur(); // bouton cliqué la fois d'avant
  document.body.className = '';
  $('#back').className = '';
  $('#back').replaceChildren();
  backdrop(mine);
  $('#on').hidden = !on;
  $('#off').hidden = on;
  for (const k of document.querySelectorAll('.k-shot')) k.textContent = shotKey;
  clearInterval(clock);
  if (on) {
    $('#game').textContent = status.game;
    $('#k-marker').textContent = markerKey;
    $('#k-record').textContent = recordKey;
    const tick = () => { $('#time').textContent = hms(Math.max(0, Date.now() / 1000 - status.since)); };
    tick();
    clock = setInterval(tick, 1000);
    return;
  }
  const target = status.paused || game;
  $('#start').hidden = !target;
  $('#start').textContent = `${status.paused ? 'Reprendre' : 'Enregistrer'} ${target}`;
  $('.scroll').scrollTop = 0;
  $('#screens').replaceChildren();
  $('#windows').replaceChildren();
  sources(mine);
});

window.__TAURI__.event.listen('menu-close', () => act('close'));
addEventListener('blur', () => act('hide'));
addEventListener('keydown', e => { if (e.key === 'Escape') act('close'); });
document.addEventListener('click', e => {
  if (Date.now() - opened < 350) return; // clic donné au jeu au moment d'ouvrir : jamais sur un bouton
  const b = e.target.closest('[data-act]');
  if (b) act(b.dataset.act, Number(b.dataset.id || 0));
});
// À côté : ferme dès l'appui, même pendant l'ouverture.
document.addEventListener('pointerdown', e => { if (!e.target.closest('main')) act('close'); });
