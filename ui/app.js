'use strict';
const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = s => document.querySelector(s);

const S = { sessions: [], clips: [], trash: [], covers: {}, list: 'clips', view: 'clips', q: '', cfg: null, sel: new Set(), selMode: false, vis: [], anchor: -1, game: null, favOnly: false };

/* ---------- helpers ---------- */
const ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ESC[c]);
const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);
const p2 = n => String(n).padStart(2, '0');
const nf = new Intl.NumberFormat('fr-FR', { maximumFractionDigits: 1 });
const fmtSize = b => b >= 2 ** 30 ? nf.format(b / 2 ** 30) + ' Go' : b >= 2 ** 20 ? nf.format(b / 2 ** 20) + ' Mo' : nf.format(b / 1024) + ' Ko';
const hms = s => { s = Math.max(0, Math.floor(s)); return `${Math.floor(s / 3600)}:${p2(Math.floor(s / 60) % 60)}:${p2(s % 60)}`; };
const fmtDur = s => s >= 3600 ? hms(s) : `${Math.floor(s / 60)}:${p2(Math.floor(s) % 60)}`;
const fmtT = s => { s = Math.max(0, s || 0); return `${fmtDur(s)}.${Math.floor(s * 10) % 10}`; };
const fmtDate = t => {
  const d = Date.now() / 1000 - t;
  if (d < 60) return "à l'instant";
  if (d < 3600) return `il y a ${Math.floor(d / 60)} min`;
  if (d < 86400) return `il y a ${Math.floor(d / 3600)} h`;
  const x = new Date(t * 1000);
  return `${p2(x.getDate())}/${p2(x.getMonth() + 1)} ${p2(x.getHours())}:${p2(x.getMinutes())}`;
};

function toast(msg, err) {
  const el = document.createElement('div');
  el.className = 'toast' + (err ? ' err' : '');
  el.textContent = msg;
  $('#toasts').append(el);
  setTimeout(() => el.remove(), err ? 6000 : 3000);
}

// Invoke wrapper: errors become a toast and the call resolves to undefined.
async function call(cmd, args) {
  try { return await invoke(cmd, args); } catch (e) { toast(String(e), e !== 'Export annulé'); }
}

function ask(text, ok = 'Supprimer') {
  const d = $('#modal');
  $('#modal-text').textContent = text;
  $('#modal [value=ok]').textContent = ok;
  d.returnValue = '';
  d.showModal();
  return new Promise(res => d.addEventListener('close', () => res(d.returnValue === 'ok'), { once: true }));
}

/* Menu « ⋯ » : menu(bouton, [[libellé, action, 'danger'?], ...]). Se ferme au clic ailleurs ou sur Échap. */
const menuEl = document.createElement('div');
menuEl.className = 'menu';
menuEl.hidden = true;
document.body.append(menuEl);
function menu(anchor, items) {
  menuEl.innerHTML = items.map(([l, , k], i) => `<button data-i="${i}" class="${k || ''}">${esc(l)}</button>`).join('');
  menuEl.onclick = e => { const b = e.target.closest('button'); if (!b) return; menuEl.hidden = true; items[+b.dataset.i][1](); };
  menuEl.hidden = false;
  const w = menuEl.offsetWidth, h = menuEl.offsetHeight; // anchor : un bouton, ou {x, y} pour un clic droit
  const r = anchor.getBoundingClientRect?.() ?? { right: anchor.x + w, top: anchor.y, bottom: anchor.y - 4 };
  menuEl.style.left = clamp(r.right - w, 4, innerWidth - w - 4) + 'px';
  menuEl.style.top = (r.bottom + 4 + h > innerHeight ? r.top - h - 4 : r.bottom + 4) + 'px';
}
document.addEventListener('pointerdown', e => { if (!menuEl.hidden && !menuEl.contains(e.target)) menuEl.hidden = true; }, true);
document.addEventListener('keydown', e => { if (e.key === 'Escape') menuEl.hidden = true; });

/* Images d'une vidéo sans toucher au lecteur : un second <video> caché, une image à la fois.
   g = grabber(src) ; g.grab(t, w, h, vivant?) → ImageBitmap ou null ; g.close() lâche le fichier (renommer, supprimer). */
function grabber(src) {
  const v = document.createElement('video');
  v.muted = true;
  v.preload = 'auto';
  v.src = src;
  const ready = new Promise(r => { v.addEventListener('loadeddata', r, { once: true }); v.addEventListener('error', r, { once: true }); });
  let chain = Promise.resolve(), dead = false;
  return {
    grab(t, w, h, alive = () => true) {
      return (chain = chain.then(async () => {
        await ready;
        if (dead || !alive() || v.error) return null;
        v.currentTime = Math.max(0, Math.min(t, (v.duration || t) - 0.05));
        await new Promise(r => { v.addEventListener('seeked', r, { once: true }); setTimeout(r, 3000); });
        if (dead || !alive()) return null;
        return createImageBitmap(v, { resizeWidth: Math.round(w), resizeHeight: Math.round(h), resizeQuality: 'medium' });
      }).catch(() => null));
    },
    close() { dead = true; v.removeAttribute('src'); v.load(); },
  };
}

/* Suppression : une confirmation, et une seconde si des repères n'ont jamais été clippés. */
async function confirmDelete(list) {
  const k = list.length, size = list.reduce((a, m) => a + m.size, 0);
  const what = k === 1 ? `« ${list[0].name} »` : `${k} éléments (${fmtSize(size)})`;
  if (!await ask(`Supprimer ${what} ? ${k === 1 ? 'Il ira' : 'Ils iront'} dans Supprimés récemment pendant 30 jours.${list.some(m => m.link) ? ' Ce qui est en ligne y restera.' : ''}`)) return false;
  const n = list.reduce((a, m) => a + (m.unclipped || 0), 0);
  if (!n) return true;
  const ses = list.filter(m => m.unclipped).length;
  return ask(`${n} repère${n > 1 ? 's' : ''} ${ses > 1 ? `dans ${ses} sessions ` : ''}n'${n > 1 ? 'ont' : 'a'} jamais été clippé${n > 1 ? 's' : ''}. Supprimer quand même ?`, 'Supprimer quand même');
}

/* ---------- navigation ---------- */
function show(view) {
  stopPreview();
  if (S.view === 'editor' && view !== 'editor') closeEditor();
  S.view = view;
  const isList = view === 'clips' || view === 'sessions';
  if (isList && S.list !== view) { clearSel(); S.game = null; }
  if (isList) S.list = view;
  $('#list').hidden = !isList;
  $('#editor').hidden = view !== 'editor';
  $('#settings').hidden = view !== 'settings';
  $('#trash').hidden = view !== 'trash';
  if (view === 'trash') renderTrash();
  const navOn = view === 'editor' || view === 'trash' ? S.list : view;
  for (const b of document.querySelectorAll('.nav')) b.classList.toggle('on', b.dataset.view === navOn);
  if (isList) renderList();
  if (view === 'settings') openSettings();
  renderTools();
}

/* ---------- lists ---------- */
const grid = $('#grid');

// Poids d'un fichier : le chiffre en grand, et une barre comparée au plus lourd de la liste.
const bigSize = b => fmtSize(b).replace(/ (\S+)$/, ' <small>$1</small>');
const heaviest = list => Math.max(1, ...list.map(m => m.size));
const meta = (m, sub, max) => `<div class="meta"><div class="name" title="${esc(m.name)}">${esc(m.name)}</div><b class="size">${bigSize(m.size)}</b>
<div class="sub">${sub}</div><span class="weight"><i style="width:${m.size / max * 100}%"></i></span></div>`;

// Clips en cours de mise en ligne : chemin → pourcentage. Dans la carte, pour survivre à une liste redessinée.
const UP = new Map();
const upNote = p => `<span class="note up"><b>Mise en ligne… ${p} %</b><i style="width:${p}%"></i></span>`;

const card = (m, i, max) => `<article class="card${m.recording ? ' live' : ''}${m.favorite ? ' fav' : ''}${S.sel.has(m.path) ? ' picked' : ''}" data-i="${i}">
<div class="thumb">${m.thumb ? `<img src="${esc(convertFileSrc(m.thumb))}" loading="lazy" decoding="async" alt="">` : '<i class="ph">&#xE714;</i>'}
<span class="badge dur"${m.no_room ? ' title="Pas assez de place pour réparer la fin coupée : nouvel essai au prochain démarrage de Clippy"' : ''}>${m.recording ? '● REC' : m.no_room ? 'À réparer' : m.duration ? fmtDur(m.duration) : ''}</span>
${m.favorite ? '<span class="badge fav" title="Favori">&#xE735;</span>' : ''}
${m.markers?.length ? `<span class="badge marks">${m.markers.length} repère${m.markers.length > 1 ? 's' : ''}</span>` : ''}
${m.link ? '<span class="badge online" title="Visible par toute personne qui a le lien">En ligne</span>' : ''}${UP.has(m.path) ? upNote(UP.get(m.path)) : ''}</div>
${meta(m, (m.game && !m.name.startsWith(m.game) ? esc(m.game) + ' · ' : '') + fmtDate(m.modified), max)}
${m.recording ? '' : `<button class="pick" data-act="pick" title="Sélectionner" aria-pressed="${S.sel.has(m.path)}"></button>
<div class="acts">${S.list === 'clips' ? `<button class="txt" data-act="discord" title="Copier pour Discord : Ctrl+V dans un salon">Discord</button><button class="txt" data-act="link" title="${m.link ? 'Copier le lien' : 'Mettre en ligne sur Catbox et copier le lien'}">Lien</button>` : ''}<button data-act="fav" title="${m.favorite ? 'Retirer des favoris' : 'Favori : jamais supprimé automatiquement'}">${m.favorite ? '&#xE735;' : '&#xE734;'}</button><button data-act="more" title="Renommer, dossier, supprimer">&#xE712;</button></div>`}
</article>`;


const DAY = 86400000;
const dayLabel = t => {
  const d = new Date(t * 1000), today = new Date().setHours(0, 0, 0, 0), k = d.setHours(0, 0, 0, 0);
  if (k === today) return "Aujourd'hui";
  if (k === today - DAY) return 'Hier';
  return d.toLocaleDateString('fr-FR', { weekday: 'long', day: 'numeric', month: 'long' });
};

function renderList() {
  stopPreview();
  const kind = S.list, items = S[kind], q = S.q.toLowerCase();
  // Sessions rangées par jour ; les clips forment un seul mur, du plus récent au plus ancien.
  const groups = new Map();
  items.forEach((m, i) => {
    if (q && !m.name.toLowerCase().includes(q) && !(m.game || '').toLowerCase().includes(q)) return;
    if (S.favOnly && !m.favorite) return;
    if (S.game && (m.game || '—') !== S.game) return;
    const key = kind === 'clips' ? '' : dayLabel(m.modified);
    if (!groups.has(key)) groups.set(key, { list: [] });
    groups.get(key).list.push(i);
  });
  const max = heaviest(items);
  let html = '';
  S.vis = [];
  S.groups = new Map();
  for (const [key, g] of groups) {
    S.groups.set(key, g.list.map(i => items[i].path));
    if (key) html += `<h4 class="day" data-g="${esc(key)}" title="Sélectionner la journée">${esc(key)}</h4>`;
    for (const i of g.list) { S.vis.push(i); html += card(items[i], i, max); }
  }
  // Drop selected items that vanished (deleted elsewhere, renamed).
  const paths = new Set(items.map(m => m.path));
  for (const p of S.sel) if (!paths.has(p)) S.sel.delete(p);
  const empty = S.favOnly ? 'Aucun favori.' : q || S.game ? 'Aucun résultat.' : kind === 'clips' ? 'Aucun clip.' : 'Aucune session.';
  grid.innerHTML = html || `<div class="empty">${empty}</div>`;
  drawSelBar();
}

/* ---------- selection (Ctrl/Maj+clic, mode Sélectionner, Ctrl+A, Suppr, Échap) ---------- */
function drawSelBar() {
  const items = S[S.list], k = S.sel.size;
  grid.classList.toggle('picking', S.selMode || k > 0);
  $('#sel-mode').classList.toggle('on', S.selMode);
  $('#selbar').hidden = !S.selMode && !k;
  const size = items.reduce((a, m) => a + (S.sel.has(m.path) ? m.size : 0), 0);
  $('#sel-n').textContent = k ? `${k} sélectionné${k > 1 ? 's' : ''} · ${fmtSize(size)}` : 'Clique sur les éléments à sélectionner';
  $('#sel-del').disabled = !k;
  for (const el of grid.querySelectorAll('.card')) {
    const on = S.sel.has(items[el.dataset.i]?.path);
    el.classList.toggle('picked', on);
    el.querySelector('.pick')?.setAttribute('aria-pressed', on);
  }
}
function clearSel() { S.sel.clear(); S.selMode = false; S.anchor = -1; }
function pick(i, range) {
  const items = S[S.list];
  if (range && S.anchor >= 0) {
    const a = S.vis.indexOf(S.anchor), b = S.vis.indexOf(i);
    for (const j of S.vis.slice(Math.min(a, b), Math.max(a, b) + 1)) if (!items[j].recording) S.sel.add(items[j].path);
  } else {
    const p = items[i].path;
    if (!S.sel.delete(p)) S.sel.add(p);
    S.anchor = i;
  }
  drawSelBar();
}
function selectAll() {
  for (const i of S.vis) if (!S[S.list][i].recording) S.sel.add(S[S.list][i].path);
  drawSelBar();
}
async function deleteSel() {
  const list = S[S.list].filter(m => S.sel.has(m.path)), k = list.length;
  if (!k) return;
  if (!await confirmDelete(list)) return;
  $('#sel-del').disabled = true;
  let ok = 0;
  for (const m of list) if (await call('delete_media', { path: m.path }) !== undefined) ok++;
  clearSel();
  toast(`${ok} supprimé${ok > 1 ? 's' : ''}`);
  loadMedia();
}
$('#sel-mode').addEventListener('click', () => { S.selMode = !S.selMode; if (!S.selMode) S.sel.clear(); drawSelBar(); });
$('#sel-all').addEventListener('click', selectAll);
$('#sel-none').addEventListener('click', () => { clearSel(); drawSelBar(); });
$('#sel-del').addEventListener('click', deleteSel);
document.addEventListener('keydown', e => {
  if (S.view !== S.list || document.querySelector('dialog[open]') || e.target.matches('input, textarea, select')) return;
  if (e.ctrlKey && e.key.toLowerCase() === 'a') { selectAll(); e.preventDefault(); }
  else if (e.key === 'Delete' && S.sel.size) deleteSel();
  else if (e.key === 'Escape' && (S.sel.size || S.selMode)) { clearSel(); drawSelBar(); }
});

/* ---------- Supprimés récemment : 30 jours avant l'effacement définitif ---------- */
const trashGrid = $('#trash-grid');
const daysLeft = m => Math.max(0, Math.ceil((m.deleted + 30 * 86400 - Date.now() / 1000) / 86400));
function renderTrash() {
  const items = S.trash, max = heaviest(items);
  $('#trash-info').textContent = `${items.length} · ${fmtSize(items.reduce((a, m) => a + m.size, 0))}`;
  $('#trash-empty').disabled = !items.length;
  trashGrid.innerHTML = items.map((m, i) => `<article class="card gone" data-i="${i}">
<div class="thumb">${m.thumb ? `<img src="${esc(convertFileSrc(m.thumb))}" loading="lazy" decoding="async" alt="">` : '<i class="ph">&#xE714;</i>'}
<span class="badge dur">${m.duration ? fmtDur(m.duration) : ''}</span></div>
${meta(m, `${/[\\/]Sessions[\\/][^\\/]*$/.test(m.path) ? 'Session' : 'Clip'}${m.deleted ? ` · encore ${daysLeft(m)} j` : ''}`, max)}
<div class="acts"><button data-act="restore" title="Restaurer">&#xE777;</button><button data-act="delete" title="Supprimer définitivement">&#xE74D;</button></div>
</article>`).join('') || '<div class="empty">Aucun élément supprimé.</div>';
}
trashGrid.addEventListener('click', async e => {
  const act = e.target.closest('[data-act]')?.dataset.act, m = S.trash[e.target.closest('.card')?.dataset.i];
  if (!m || !act) return;
  if (act === 'restore') { if (await call('restore_media', { path: m.path }) !== undefined) { toast('Restauré'); loadMedia(); } return; }
  if (!await ask(`Supprimer définitivement « ${m.name} » (${fmtSize(m.size)}) ? Le fichier sera effacé du disque : c'est irréversible.`, 'Supprimer définitivement')) return;
  if (await call('purge_media', { path: m.path }) !== undefined) { toast('Supprimé définitivement'); loadMedia(); }
});
$('#trash-empty').addEventListener('click', async () => {
  const list = S.trash, k = list.length;
  if (!k || !await ask(`Supprimer définitivement ${k} élément${k > 1 ? 's' : ''} (${fmtSize(list.reduce((a, m) => a + m.size, 0))}) ? ${k > 1 ? 'Ils seront effacés' : 'Il sera effacé'} du disque : c'est irréversible.`, 'Supprimer définitivement')) return;
  let ok = 0;
  for (const m of list) if (await call('purge_media', { path: m.path }) !== undefined) ok++;
  toast(`${ok} supprimé${ok > 1 ? 's' : ''} définitivement`);
  loadMedia();
});

let mediaTimer = 0;
async function loadMedia() {
  const r = await call('list_media');
  if (!r) return;
  S.sessions = r.sessions || [];
  S.clips = r.clips || [];
  S.trash = r.trash || [];
  S.covers = r.covers || {};
  if (S.view === 'clips' || S.view === 'sessions') renderList();
  if (S.view === 'trash') renderTrash();
  renderTools();
}

/* ---------- barre d'outils des listes : jeux, favoris, disque ---------- */
const hm = t => { const x = new Date(t * 1000); return `${p2(x.getHours())}:${p2(x.getMinutes())}`; };
const plural = (n, w) => `${n} ${w}${n > 1 ? 's' : ''}`;
const WINDOWS = '<svg viewBox="0 0 23 23" aria-hidden="true"><path fill="#0a84d8" d="M0 0h11v11H0zM12 0h11v11H12zM0 12h11v11H0zM12 12h11v11H12z"/></svg>'; // tuile d'un écran filmé
function renderTools() {
  // Listes triées du plus récent au plus ancien : les jeux sortent dans l'ordre des dernières parties.
  const games = new Map();
  for (const m of S[S.list]) {
    const k = m.game || '—', g = games.get(k) || { n: 0, img: S.covers[k] };
    g.n++;
    g.img ||= m.thumb; // sans jaquette : la dernière image du jeu
    games.set(k, g);
  }
  const f = (attr, label, on) => `<button class="filtre${on ? ' on' : ''}" ${attr} aria-pressed="${!!on}">${label}</button>`;
  $('#filters').innerHTML = f('data-g=""', 'Tous les jeux', !S.game) + f('data-fav="1"', '<i class="star">&#xE735;</i> Favoris', S.favOnly);
  const unit = S.list === 'clips' ? 'clip' : 'session', box = $('#games'), x = box.scrollLeft;
  box.innerHTML = [...games].map(([g, { n, img }]) => `<button class="game${S.game === g ? ' on' : ''}" data-g="${esc(g)}" title="${esc(g)}" aria-pressed="${S.game === g}">
<span class="cover${/\.ico$/i.test(img) ? ' ico' : ''}">${/^Écran \d+$/.test(g) && !S.covers[g] ? WINDOWS : img ? `<img src="${esc(convertFileSrc(img))}" decoding="async" alt="">` : '<i class="ph">&#xE7FC;</i>'}</span><b>${esc(g)}</b><small>${plural(n, unit)}</small></button>`).join('');
  box.scrollLeft = x;
  box.hidden = !games.size;
  // Jauge : sessions, clips et supprimés sur la limite des sessions (ou le total s'il la dépasse).
  const size = l => l.reduce((a, m) => a + m.size, 0), [ss, cs, ts] = [size(S.sessions), size(S.clips), size(S.trash)];
  const lim = (S.cfg?.maxStorageGb || 0) * 2 ** 30, tot = Math.max(lim, ss + cs + ts, 1), w = b => `style="width:${b / tot * 100}%"`;
  $('#disk').innerHTML = `<span class="gauge"><i class="g-s" ${w(ss)}></i><i class="g-c" ${w(cs)}></i><i class="g-t" ${w(ts)}></i></span><b class="size">${bigSize(ss)}</b>${lim ? ` sur ${S.cfg.maxStorageGb} Go` : ''}`;
  $('#disk').hidden = S.list === 'clips';
  $('#disk').title = `Sessions ${fmtSize(ss)} · Clips ${fmtSize(cs)} · Supprimés ${fmtSize(ts)}\nAu-delà de la limite, les sessions les plus anciennes sont supprimées (sauf les favoris)`;
}
for (const box of [$('#filters'), $('#games')]) box.addEventListener('click', e => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.dataset.fav) S.favOnly = !S.favOnly; else S.game = b.dataset.g === S.game ? null : b.dataset.g || null;
  renderList();
  renderTools();
  if (b.classList.contains('game')) box.querySelector(`[data-g="${CSS.escape(b.dataset.g)}"]`)?.focus(); // redessiné : le clavier reste sur le jeu
});
$('#to-trash').addEventListener('click', () => show('trash'));
$('#trash-back').addEventListener('click', () => show(S.list));
const loadMediaSoon = () => { clearTimeout(mediaTimer); mediaTimer = setTimeout(loadMedia, 250); };

grid.addEventListener('click', async e => {
  const day = e.target.closest('.day');
  if (day) { // clic sur un en-tête : sélectionne (ou désélectionne) tout le groupe
    const live = new Set(S[S.list].filter(m => m.recording).map(m => m.path));
    const ps = (S.groups.get(day.dataset.g) || []).filter(p => !live.has(p));
    const all = ps.every(p => S.sel.has(p));
    for (const p of ps) all ? S.sel.delete(p) : S.sel.add(p);
    return drawSelBar();
  }
  const el = e.target.closest('.card');
  if (!el || el.classList.contains('live') || e.target.tagName === 'INPUT') return;
  const m = S[S.list][el.dataset.i];
  const act = e.target.closest('[data-act]')?.dataset.act;
  if (act === 'pick' || e.ctrlKey || e.shiftKey || ((S.selMode || S.sel.size) && !act)) pick(+el.dataset.i, e.shiftKey);
  else if (act === 'fav') { if (await call('set_favorite', { path: m.path, on: !m.favorite }) !== undefined) loadMedia(); }
  else if (act === 'reveal') call('reveal', { path: m.path });
  else if (act === 'discord') shareCard(el, m);
  else if (act === 'link') linkCard(el, m);
  else if (act === 'more') cardMenu(e.target.closest('button'), el, m);
  else openEditor(m);
});
grid.addEventListener('contextmenu', e => {
  const el = e.target.closest('.card');
  if (!el || el.classList.contains('live') || e.target.tagName === 'INPUT') return;
  e.preventDefault();
  cardMenu({ x: e.clientX, y: e.clientY }, el, S[S.list][el.dataset.i]);
});
function cardMenu(at, el, m) {
  menu(at, [
    ['Renommer', () => { stopPreview(); rename(el, m); }],
    ['Ouvrir le dossier', () => call('reveal', { path: m.path })],
    ...(m.link ? [['Retirer d\'Internet', () => unlink(m)]] : []),
    ['Supprimer', async () => {
      stopPreview(); // libère le fichier
      if (!await confirmDelete([m])) return;
      if (await call('delete_media', { path: m.path }) !== undefined) { toast('Supprimé'); loadMedia(); }
    }, 'danger'],
  ]);
}

/* Copier pour Discord depuis la carte : l'état s'affiche sur la vignette, pas dans un coin de l'écran. */
async function shareCard(el, m) {
  await cardNote(el, 'Préparation pour Discord…', 'Copié · Ctrl+V dans Discord', () => call('share_discord', { path: m.path }));
}
async function cardNote(el, doing, done, job) {
  const note = document.createElement('span');
  note.className = 'note';
  note.innerHTML = `<b>${esc(doing)}</b>`;
  el.querySelector('.thumb').append(note);
  const res = await job();
  if (res === undefined) return note.remove();
  if (!note.isConnected) toast(done); // liste redessinée entre-temps
  note.firstChild.textContent = done;
  note.classList.add('done');
  setTimeout(() => note.remove(), 2500);
  return res;
}

/* Lien public. Sans clé Catbox, on ouvre le réglage à remplir. */
async function linkCard(el, m) {
  if (!S.cfg?.catboxKey) {
    show('settings');
    showSec('s-sys');
    F.elements.catboxKey.focus();
    return toast('Il manque la clé Catbox', true);
  }
  if (m.link) return cardNote(el, 'Copie du lien…', 'Lien copié', () => call('share_link', { path: m.path }));
  if (UP.has(m.path)) return;
  linkProgress(m.path, 0);
  const url = await call('share_link', { path: m.path });
  UP.delete(m.path);
  cardOf(m.path)?.querySelector('.note.up')?.remove();
  if (!url) return;
  setLink(m.path, url);
  toast(`Lien copié : ${m.name}`);
}
// Carte affichée de ce clip, s'il y en a une (autre page, filtre, liste redessinée pendant l'envoi).
const cardOf = path => S.list === 'clips' && [...grid.querySelectorAll('.card')].find(el => S.clips[el.dataset.i]?.path === path) || null;
function linkProgress(path, p) {
  UP.set(path, p);
  const th = cardOf(path)?.querySelector('.thumb');
  th?.querySelector('.note')?.remove();
  th?.insertAdjacentHTML('beforeend', upNote(p));
}
async function unlink(m) {
  if (!await ask(`Retirer « ${m.name} » d'Internet ? Son lien ne marchera plus.`, 'Retirer')) return;
  toast('Retrait en cours…');
  if (await call('unshare_link', { path: m.path }) === undefined) return;
  setLink(m.path, '');
  toast('Retiré d\'Internet');
}
function setLink(path, link) {
  const m = S.clips.find(c => c.path === path);
  if (!m) return;
  m.link = link;
  if (S.list === 'clips') renderList();
}

/* Aperçu au survol d'un clip : la vidéo joue en silence dans la vignette, avec sa progression. */
let pv = null, pvTimer = 0;
function stopPreview() {
  clearTimeout(pvTimer);
  if (!pv) return;
  pv.v.removeAttribute('src');
  pv.v.load();
  pv.v.remove();
  pv.bar.remove();
  pv = null;
}
grid.addEventListener('pointerover', e => {
  const th = e.target.closest('.thumb'), el = th?.closest('.card');
  if (pv?.th === th && th) return;
  stopPreview();
  if (!th || S.list !== 'clips' || S.view !== 'clips' || el.classList.contains('live') || S.selMode || S.sel.size) return;
  const m = S.clips[el.dataset.i];
  pvTimer = setTimeout(() => {
    const v = document.createElement('video'), bar = document.createElement('span');
    Object.assign(v, { muted: true, loop: true, autoplay: true, className: 'pv' });
    v.src = convertFileSrc(m.path);
    bar.className = 'pvbar';
    v.addEventListener('timeupdate', () => bar.style.setProperty('--p', v.duration ? v.currentTime / v.duration : 0));
    th.append(v, bar);
    pv = { th, v, bar };
  }, 350);
});
grid.addEventListener('pointerleave', stopPreview);

function rename(el, m) {
  const box = el.querySelector('.name'), inp = document.createElement('input');
  inp.value = m.name;
  inp.spellcheck = false;
  box.replaceChildren(inp);
  inp.focus();
  inp.select();
  let done = false;
  const finish = async ok => {
    if (done) return;
    done = true;
    const v = inp.value.trim();
    if (ok && v && v !== m.name && await call('rename_media', { path: m.path, newName: v }) !== undefined) {
      toast('Renommé');
      return loadMedia();
    }
    box.textContent = m.name;
  };
  inp.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') finish(true);
    else if (e.key === 'Escape') finish(false);
  });
  inp.addEventListener('blur', () => finish(true));
}

$('#q').addEventListener('input', e => { S.q = e.target.value; renderList(); });

/* ---------- recording status ---------- */
let clock = 0;
function applyStatus(st) {
  const on = !!st?.recording;
  $('#rec').classList.toggle('on', on);
  const paused = !on && st?.paused;
  $('#rec').classList.toggle('paused', !!paused);
  $('#rec-game').textContent = on ? (st.game || 'Enregistrement') + (st.manual ? ' (manuel)' : '') : paused ? `${st.paused} en pause` : 'Attend un jeu';
  $('#rec-btn').textContent = on ? 'Arrêter' : paused ? 'Reprendre' : 'Enregistrer';
  $('#rec-stop').hidden = !paused;
  clearInterval(clock);
  const t = $('#rec-time');
  if (!on) { t.textContent = ''; return; }
  const since = st.since || Date.now() / 1000;
  const tick = () => { t.textContent = hms(Date.now() / 1000 - since); };
  tick();
  clock = setInterval(tick, 1000);
}

$('#rec-btn').addEventListener('click', async e => {
  const b = e.currentTarget;
  b.disabled = true;
  const st = await call('toggle_recording');
  b.disabled = false;
  if (st) applyStatus(st);
});

$('#rec-stop').addEventListener('click', async () => { const st = await call('dismiss_pause'); if (st) applyStatus(st); });

/* Choix de la source : un écran parmi tous, ou n'importe quelle fenêtre ouverte, avec un aperçu en direct. */
let thumbTimer = 0;
async function refreshThumbs() {
  const d = $('#src-dlg');
  for (const img of d.querySelectorAll('img[data-kind]')) {
    if (!d.open) return;
    try {
      const buf = await invoke('source_thumb', { kind: img.dataset.kind, id: Number(img.dataset.id) });
      const old = img.src;
      img.src = URL.createObjectURL(new Blob([buf], { type: 'image/bmp' }));
      if (old.startsWith('blob:')) URL.revokeObjectURL(old);
    } catch { /* fenêtre fermée entre-temps : on garde la dernière image */ }
  }
  if (d.open) thumbTimer = setTimeout(refreshThumbs, 1000);
}

$('#src-btn').addEventListener('click', async () => {
  const r = await call('list_sources');
  if (!r) return;
  const [screens, wins] = r;
  const card = (kind, id, name, info, min) => `<button class="src-card" value="" data-kind="${kind}" data-id="${id}">
    <span class="src-img">${min ? '<em>Réduite, elle s\'ouvrira au clic</em>' : `<img alt="" data-kind="${kind}" data-id="${id}">`}</span>
    <b title="${esc(name)}">${esc(name)}</b><span class="m">${esc(info)}</span></button>`;
  $('#src-screens').innerHTML = screens.map(s => card('screen', s.idx, `Écran ${s.idx + 1}${s.primary ? ' (principal)' : ''}`, `${s.w} × ${s.h}`)).join('');
  $('#src-windows').innerHTML = wins.map(w => card('window', w.hwnd, w.title, w.exe, w.minimized)).join('') || '<p class="m">Aucune fenêtre ouverte.</p>';
  $('#src-dlg').showModal();
  clearTimeout(thumbTimer);
  refreshThumbs();
});
$('#src-dlg').addEventListener('close', () => clearTimeout(thumbTimer));
$('#src-dlg').addEventListener('click', async e => {
  const b = e.target.closest('button[data-kind]');
  if (!b) return;
  $('#src-dlg').close();
  const st = await call('record_source', { kind: b.dataset.kind, id: Number(b.dataset.id) });
  if (st) applyStatus(st);
});

const showHint = () => {
  const c = S.cfg || {};
  $('#rec').title = $('#hint').textContent = [['menuHotkey', 'menu'], ['markerHotkey', 'marqueur'], ['clipHotkey', 'clip'], ['clipEndHotkey', 'fin de clip'], ['shotHotkey', 'capture d\'écran'], ['recordHotkey', 'enregistrer']]
    .filter(([k]) => c[k]).map(([k, l]) => `${c[k]} : ${l}`).join(' · ');
};

/* ---------- editor ---------- */
const V = $('#video'), tl = $('#tl'), stage = $('#stage'), ov = $('#ov'), cropEl = $('#crop');
const E = {
  m: null, dur: 0, inT: 0, outT: 0, raf: 0, drag: null, crop: null, ratio: 0, cropOn: false, cd: null,
  segs: [], trVol: [], aud: [], gen: 0, first: null, cur: -1, peaks: null, peaksP: Promise.resolve(), tw: null,
};
const pct = t => (E.dur ? clamp(t / E.dur, 0, 1) * 100 : 0) + '%';
const markers = () => E.m?.markers || [];

// Depuis une autre page : le retour montre les sessions.
function openSession(m) {
  if (S.list !== 'sessions') { clearSel(); S.game = null; }
  S.list = 'sessions';
  openEditor(m);
}
function openEditor(m) {
  if (S.view === 'editor') closeEditor(); // passage direct d'une vidéo à l'autre
  E.m = m;
  E.dur = m.duration || 0;
  E.inT = 0;
  E.outT = E.dur;
  E.crop = null;
  E.segs = [];
  E.first = m.markers?.length ? m.markers[0] : null;
  E.peaks = null;
  setZoom(1, 0);
  Object.assign(H, { past: [], future: [], cur: null });
  $('#ed-title').textContent = m.name;
  $('#ed-sub').innerHTML = `<b class="size">${bigSize(m.size)}</b> ${S.list === 'sessions' ? `${hm(m.modified - E.dur)} – ${hm(m.modified)}` : `${esc(m.game || '—')} · ${fmtDate(m.modified)}`}`;
  drawFav();
  $('#clip-name').value = '';
  setCrop(false);
  show('editor');
  V.src = convertFileSrc(m.path);
  film.g = grabber(convertFileSrc(m.path));
  drawFilm();
  drawMarks();
  drawRange();
  drawSegs();
  drawHead();
  loadWave(m);
  setupTracks(m);
}

/* Forme d'onde de la piste « Tout » sous la timeline (10 valeurs par seconde, 0-255 = -60…0 dB). */
function loadWave(m) {
  const gen = E.gen;
  (E.peaksP = call('waveform', { path: m.path })).then(w => {
    if (!w || gen !== E.gen || E.m !== m) return;
    E.peaks = w;
    drawWave();
  });
}
const wave = $('#tl-wave');
/* Une couleur par piste, la même sur la frise et sur la pastille. */
const TR_COLORS = ['#7c9cff', '#4cc38a', '#f2855a', '#b18cf2', '#3fc1c9', '#ef6f9c', '#c9c45a'];
const trColor = i => TR_COLORS[(i - 1) % TR_COLORS.length];
const lanes = $('#tl-lanes');
// Pistes réelles (ni « Tout » ni emplacement vide), dans l'ordre de la vidéo.
const trIdx = () => (E.m?.tracks || []).flatMap((l, i) => (i && l ? [i] : []));
/* Pistes séparées : repliées = l'onde grise du mélange ; dépliées = une ligne par source à la place du mélange. */
function setSplit() {
  const on = !$('#tl-split').hidden && localStorage.split === '1';
  tl.classList.toggle('split', on);
  $('#tlrow').classList.toggle('split', on);
  $('#editor').style.setProperty('--n', on ? trIdx().length : 0); // la vidéo rapetisse d'autant (CSS)
  $('#tl-split').textContent = `${trIdx().length} piste${trIdx().length > 1 ? 's' : ''} ${on ? '▴' : '▾'}`;
}
$('#tl-split').addEventListener('click', () => { localStorage.split = localStorage.split === '1' ? '0' : '1'; setSplit(); drawWave(); });

// 0-255 = -60…0 dB ; le mélange se fait en amplitude, puis on revient à l'échelle en dB.
const amp = v => (v ? 10 ** ((v / 255 * 60 - 60) / 20) : 0);
const fromAmp = a => (a > 0.001 ? Math.max(0, Math.min(1, (20 * Math.log10(a) + 60) / 60)) : 0);
// Pixels à dessiner : la partie visible de la frise, plus un écran de chaque côté (zoomée, elle fait jusqu'à 30 000 px).
function seen(W) {
  const k = W / (tl.offsetWidth || 1), l = tlScroll.scrollLeft, w = tlScroll.clientWidth;
  return [Math.max(0, Math.floor((l - w) * k)), Math.min(W, Math.ceil((l + 2 * w) * k))];
}
function bins(p, W, [x0, x1]) {
  const n = p.length, per = n / W, out = new Uint8Array(W);
  for (let x = x0; x < x1; x++) {
    let v = 0;
    for (let i = Math.floor(x * per), e = Math.max(i + 1, Math.floor((x + 1) * per)); i < e && i < n; i++) v = Math.max(v, p[i]);
    out[x] = v;
  }
  return out;
}
function canvas(c) {
  const r = c.getBoundingClientRect(), dpr = devicePixelRatio || 1;
  c.width = Math.round(r.width * dpr);
  c.height = Math.round(r.height * dpr);
  return [c.getContext('2d'), c.width, c.height, dpr];
}
/* Frise : le mélange en gris (avec les volumes de chaque piste quand on les connaît) ; pistes dépliées, une ligne par piste à la place. */
let waveReq = 0;
const drawWave = () => { cancelAnimationFrame(waveReq); waveReq = requestAnimationFrame(paintWave); }; // un dessin par image, même demandé dix fois
function paintWave() {
  const [g, W, H] = canvas(wave);
  const ids = trIdx(), tw = E.tw && ids.every(i => E.tw[i]?.length) ? E.tw : null, split = tl.classList.contains('split');
  drawLanes(tw, ids, split);
  if (!W || !E.dur || split) return;
  const vis = seen(W), bs = tw && ids.map(i => bins(tw[i], W, vis)), pk = !tw && E.peaks?.length && bins(E.peaks, W, vis);
  if (!bs && !pk) return;
  g.fillStyle = '#ecebe84d';
  for (let x = vis[0]; x < vis[1]; x++) {
    const v = bs ? fromAmp(bs.reduce((s, b, k) => s + amp(b[x]) * E.trVol[ids[k]], 0)) : pk[x] / 255, h = Math.max(1, v * H);
    g.fillRect(x, (H - h) / 2, 1, h);
  }
}

/* Bande d'images au-dessus de l'onde : vignettes 16:9 sur toute la largeur de la frise, prises par un second
   <video> (grabber) sans toucher au lecteur. Une vignette déjà prise dont le temps tombe dans la case resert
   (zoom, défilement) ; seulement les cases visibles et un écran de chaque côté, jamais pendant un saut du lecteur ; chaque nouveau dessin annule la génération précédente. */
const film = { el: $('#tl-film'), g: null, cache: new Map(), gen: 0, timer: 0 };
async function drawFilm() {
  const gen = ++film.gen, [g, W, H] = canvas(film.el);
  if (!W || !H || !E.dur || !film.g) return;
  const tw = Math.round(H * 16 / 9), per = E.dur * tw / W, n = Math.ceil(W / tw), have = [...film.cache.keys()], todo = [], [x0, x1] = seen(W);
  for (let k = 0; k < n; k++) {
    const t = have.find(x => x >= k * per && x < (k + 1) * per);
    if (t != null) g.drawImage(film.cache.get(t), k * tw, 0, tw, H);
    else if ((k + 1) * tw > x0 && k * tw < x1) todo.push(k);
  }
  const mid = (tlScroll.scrollLeft + tlScroll.clientWidth / 2) / (tl.offsetWidth || 1) * W;
  todo.sort((a, b) => Math.abs((a + 0.5) * tw - mid) - Math.abs((b + 0.5) * tw - mid));
  const G = film.g, alive = () => gen === film.gen;
  for (const k of todo) {
    // Le lecteur passe avant les vignettes : il a ses premières images, et aucun saut depuis 300 ms.
    while (alive() && (V.readyState < 2 || V.seeking || performance.now() - sk.at < 300)) await new Promise(r => setTimeout(r, 100));
    let t = Math.min((k + 0.5) * per, E.dur - 0.05);
    if (S.list === 'sessions' && per >= 4) t = Math.floor(t / 2) * 2; // image clé : rien d'autre à décoder
    const bm = await G.grab(t, tw, H, alive);
    if (!bm || film.g !== G) return; // annulé, éditeur fermé ou vidéo illisible
    film.cache.set(t, bm);
    if (alive()) g.drawImage(bm, k * tw, 0, tw, H);
  }
}
// Zoom (molette) et défilement : on redessine une fois le geste fini.
const filmLater = () => { clearTimeout(film.timer); film.timer = setTimeout(drawFilm, 120); };
new ResizeObserver(filmLater).observe(film.el);
function closeFilm() {
  film.gen++;
  film.g?.close(); // sinon Windows refuse de renommer ou supprimer le fichier
  film.g = null;
  for (const b of film.cache.values()) b.close();
  film.cache.clear();
}
function drawLanes(tw, ids, split) {
  const [g, W, , dpr] = canvas(lanes);
  if (!W || !split) return;
  const L = 24 * dpr, H = 20 * dpr, r = 4 * dpr, vis = seen(W);
  ids.forEach((i, k) => {
    const y0 = k * L + 2 * dpr, c = trColor(i), on = E.trVol[i] > 0;
    g.fillStyle = '#1d1e21';
    g.beginPath();
    g.roundRect(0, y0, W, H, r);
    g.fill();
    if (!tw) return;
    g.fillStyle = c + (on ? 'd9' : '33');
    const pad = 2 * dpr, hh = H - 2 * pad;
    const b = bins(tw[i], W, vis);
    for (let x = vis[0]; x < vis[1]; x++) { const h = fromAmp(amp(b[x]) * Math.max(E.trVol[i], 0.3)) * hh; if (h >= 1) g.fillRect(x, y0 + pad + (hh - h) / 2, 1, h); }
  });
}
new ResizeObserver(drawWave).observe($('#tl')); // pas l'onde : masquée quand les pistes sont dépliées, elle ne signale plus rien

function closeEditor() {
  E.m = null;
  sk.want = null;
  sk.ready = false;
  E.gen++;
  cancelAnimationFrame(E.raf);
  V.pause();
  V.removeAttribute('src');
  V.load(); // frees the decoder
  closeFilm();
  for (const a of E.aud) if (a) { a.pause(); a.removeAttribute('src'); a.load(); }
  E.aud = [];
  V.muted = false;
}

$('#ed-back').addEventListener('click', () => show(S.list));

/* Renommer depuis l'éditeur : la vidéo et ses pistes sont lâchées avant (Windows refuse de renommer un fichier ouvert). */
function renameOpen() {
  const m = E.m, h = $('#ed-title');
  if (!m || m.recording || h.querySelector('input')) return;
  const inp = document.createElement('input');
  inp.value = m.name;
  inp.spellcheck = false;
  inp.className = 'ren';
  h.replaceChildren(inp);
  inp.focus();
  inp.select();
  let done = false;
  const finish = async ok => {
    if (done) return;
    done = true;
    const v = inp.value.trim();
    h.textContent = m.name;
    if (!ok || !v || v === m.name) return;
    const t = pos();
    closeEditor();
    const to = await call('rename_media', { path: m.path, newName: v });
    await loadMedia();
    const n = [...S.sessions, ...S.clips].find(x => x.path === (to ?? m.path));
    if (!n) return show(S.list);
    if (to !== undefined) toast('Renommé');
    openEditor(n);
    V.addEventListener('loadedmetadata', () => seek(t), { once: true });
  };
  inp.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') finish(true);
    else if (e.key === 'Escape') finish(false);
  });
  inp.addEventListener('blur', () => finish(true));
}
$('#ed-title').addEventListener('dblclick', renameOpen);
const drawFav = () => {
  const on = !!E.m?.favorite;
  $('#ed-fav i').textContent = on ? '\uE735' : '\uE734';
  $('#ed-fav').classList.toggle('fav', on);
  $('#ed-fav').title = on ? 'Retirer des favoris' : 'Favori : jamais supprimé automatiquement';
  // Sessions : délai avant l'effacement automatique, sauf favori.
  const days = S.list === 'sessions' && !on && S.cfg?.sessionMaxDays, left = Math.ceil((E.m?.modified + days * 86400 - Date.now() / 1000) / 86400);
  $('#ed-left').textContent = days ? (left > 0 ? `effacée dans ${left} j` : 'effacée au prochain nettoyage') : '';
};
$('#ed-fav').addEventListener('click', async () => {
  const m = E.m;
  if (!m || await call('set_favorite', { path: m.path, on: !m.favorite }) === undefined) return;
  m.favorite = !m.favorite;
  drawFav();
  renderTools();
});
async function deleteOpen() {
  const m = E.m;
  if (!m || !await confirmDelete([m])) return;
  show(S.list); // libère le fichier avant de le supprimer
  if (await call('delete_media', { path: m.path }) !== undefined) { toast('Supprimé'); loadMedia(); }
}
$('#ed-ren').addEventListener('click', renameOpen);
$('#ed-dir').addEventListener('click', () => E.m && call('reveal', { path: E.m.path }));
$('#ed-del').addEventListener('click', deleteOpen);
// Début / Fin : boutons « ici » et champs au clavier (m:ss.d ou h:mm:ss.d, ou des secondes ; Entrée pour valider).
// Points croisés, comme en montage : un début posé après la fin repousse la fin au bout de la vidéo ; une fin posée avant le début ramène le début à 0.
const setIn = t => { E.inT = clamp(t, 0, E.dur - 0.1); if (E.outT < E.inT + 0.1) E.outT = E.dur; drawRange(); };
const setOut = t => { E.outT = clamp(t, 0.1, E.dur); if (E.inT > E.outT - 0.1) E.inT = 0; drawRange(); };
$('#set-in').addEventListener('click', e => { e.preventDefault(); setIn(pos()); });
$('#set-out').addEventListener('click', e => { e.preventDefault(); setOut(pos()); });
const parseT = s => {
  const p = s.trim().replace(',', '.').split(':');
  return p.length <= 3 && p.every(x => /^\d+(\.\d*)?$/.test(x)) ? p.reduce((a, x) => a * 60 + +x, 0) : NaN;
};
for (const [id, set] of [['#in-t', setIn], ['#out-t', setOut]]) {
  const inp = $(id);
  // Au focus tout est sélectionné, la frappe remplace le temps (le mouseup du clic ne doit pas défaire la sélection).
  let fresh = false;
  inp.addEventListener('focus', () => { inp.select(); fresh = true; });
  inp.addEventListener('mouseup', e => { if (fresh) e.preventDefault(); fresh = false; });
  inp.addEventListener('change', () => { const t = parseT(inp.value); if (Number.isFinite(t)) set(t); else drawRange(); });
  inp.addEventListener('keydown', e => {
    if (e.key === 'Enter') inp.blur(); // « change » applique la valeur
    else if (e.key === 'Escape') { e.stopPropagation(); inp.value = fmtT(id === '#in-t' ? E.inT : E.outT); inp.blur(); } // avant blur, sinon « change » appliquerait la frappe
  });
  inp.addEventListener('blur', () => setTimeout(drawRange)); // valeur illisible ou inchangée : on réaffiche la vraie
}

V.addEventListener('loadedmetadata', () => {
  if (Number.isFinite(V.duration) && V.duration > 0) {
    E.dur = V.duration;
    if (E.outT <= E.inT || E.outT > E.dur) E.outT = E.dur;
  }
  filmLater();
  drawMarks();
  drawRange();
  drawSegs();
  if (E.first != null) { jumpMarker(E.first); E.first = null; }
  drawHead();
});
V.addEventListener('error', () => { if (E.m) toast('Impossible de lire cette vidéo.', true); });

/* Per-track preview: once extracted, the video is muted and one <audio> per track (1..n-1) follows it. */
function setupTracks(m) {
  // Une piste au nom vide = emplacement d'appli resté inutilisé : ni bouton ni lecture.
  const tr = m.tracks || [], on = tr.length > 1;
  E.trVol = tr.map(l => (l ? 1 : 0));
  E.tw = null;
  E.nr = !!S.cfg?.cleanMic && tr.includes('Micro');
  $('#tracks').hidden = $('#tl-split').hidden = !on;
  $('#tracks').innerHTML = on ? tr.map((l, i) => i && l ? `<div class="head" data-i="${i}" tabindex="0" role="slider" aria-label="Volume ${esc(l)}" aria-valuemin="0" aria-valuemax="100" title="Glisser : volume · double-clic : 100 %"><button class="dot" title="Couper / remettre" tabindex="-1"></button><span class="nm">${esc(l)}</span>${l === 'Micro' ? '<button class="nr" title="Enlever le souffle du micro" aria-pressed="' + E.nr + '" tabindex="-1">Sans bruit</button>' : ''}<output></output></div>` : '').join('') : '';
  for (const h of $('#tracks').children) { h.style.setProperty('--c', trColor(+h.dataset.i)); setVol(+h.dataset.i, 1); }
  setSplit();
  drawWave();
  if (!on) return;
  const gen = E.gen;
  // Formes d'onde par piste (longues à calculer sur une session : en fond, gardées en cache).
  E.peaksP.then(() => gen === E.gen && call('track_waves', { path: m.path })).then(w => {
    if (gen !== E.gen || E.m !== m || !w) return;
    E.tw = w;
    drawWave();
  });
  call('audio_tracks', { path: m.path }).then(list => {
    if (gen !== E.gen || E.m !== m || !list || list.length < 2) return;
    E.aud = list.slice(1).map((t, k) => {
      if (!t.path) return null;
      const a = new Audio(convertFileSrc(t.path));
      a.preload = 'auto';
      a.volume = V.volume * E.trVol[k + 1];
      a.playbackRate = V.playbackRate;
      a.addEventListener('loadeddata', () => { if (!V.paused) startA(a); });
      return a;
    });
    V.muted = true;
    if (E.nr) setNoise(true);
  });
}
function setVol(i, v) {
  v = Math.round(Math.max(0, Math.min(1, v)) * 100) / 100;
  E.trVol[i] = v;
  const h = $(`#tracks .head[data-i="${i}"]`);
  h.style.setProperty('--v', v);
  h.querySelector('output').textContent = `${Math.round(v * 100)} %`;
  h.setAttribute('aria-valuenow', Math.round(v * 100));
  h.classList.toggle('mute', !v);
  if (E.aud[i - 1]) E.aud[i - 1].volume = V.volume * v;
  drawWave();
}
// Micro sans bruit : même filtre à l'écoute et à l'export. La piste nettoyée se calcule la première fois,
// l'écoute la prend dès qu'elle est prête.
async function setNoise(on) {
  const b = $('#tracks .nr'), d = b.dataset, i = +b.closest('.head').dataset.i, gen = E.gen;
  const press = v => b.setAttribute('aria-pressed', E.nr = v);
  press(on);
  if (on && !d.src) {
    if (d.busy) return;
    d.busy = 1;
    const p = await call('clean_track', { path: E.m.path, track: i });
    if (gen !== E.gen) return;
    delete d.busy;
    if (!p) return press(false);
    d.src = convertFileSrc(p);
  }
  const a = E.aud[i - 1];
  if (!a) return;
  d.raw ||= a.src;
  const src = E.nr ? d.src : d.raw;
  if (a.src === src) return;
  a.src = src; // « loadeddata » la recale sur la vidéo
  a.playbackRate = V.playbackRate;
}
const muteTrack = (h, i) => { if (E.trVol[i] > 0) { h.dataset.prev = E.trVol[i]; setVol(i, 0); } else setVol(i, +(h.dataset.prev || 1)); };
// En-tête = fader : on règle le volume en glissant dessus, la pastille coupe la piste.
$('#tracks').addEventListener('pointerdown', e => {
  const h = e.target.closest('.head');
  if (!h) return;
  const i = +h.dataset.i;
  if (e.target.closest('.dot')) { muteTrack(h, i); return; }
  if (e.target.closest('.nr')) { setNoise(!E.nr); return; }
  const r = h.getBoundingClientRect(), x0 = e.clientX, v0 = E.trVol[i];
  h.setPointerCapture(e.pointerId);
  h.onpointermove = ev => setVol(i, v0 + (ev.clientX - x0) / r.width);
  h.onpointerup = h.onpointercancel = () => { h.onpointermove = null; };
});
$('#tracks').addEventListener('dblclick', e => { const h = e.target.closest('.head'); if (h && !e.target.closest('.dot, .nr')) setVol(+h.dataset.i, 1); });
$('#tracks').addEventListener('keydown', e => {
  const h = e.target.closest('.head'), d = { ArrowRight: 0.05, ArrowUp: 0.05, ArrowLeft: -0.05, ArrowDown: -0.05 }[e.key];
  if (!h || (d === undefined && e.key !== 'm')) return;
  e.preventDefault();
  e.stopPropagation(); // sinon les flèches déplacent aussi la lecture
  if (d === undefined) muteTrack(h, +h.dataset.i); else setVol(+h.dataset.i, E.trVol[+h.dataset.i] + d);
});
// Comme la vidéo : pas de saut avant que la piste soit chargée (« loadeddata » la lance alors).
const startA = a => { if (a.readyState < 2 && !a.seeking) return; a.currentTime = V.currentTime; a.play().catch(() => {}); };
const eachA = f => { for (const a of E.aud) if (a) f(a); };
// En pause les pistes ne bougent pas (jusqu'à 7 sauts de plus par mouvement) : « play » les recale.
V.addEventListener('seeking', () => { if (!V.paused) eachA(startA); });
V.addEventListener('ratechange', () => eachA(a => { a.playbackRate = V.playbackRate; }));
V.addEventListener('volumechange', () => E.aud.forEach((a, k) => { if (a) a.volume = V.volume * E.trVol[k + 1]; }));
V.addEventListener('play', () => eachA(startA));
for (const ev of ['pause', 'ended']) V.addEventListener(ev, () => eachA(a => a.pause()));

const loop = () => {
  if (E.loopSel && (pos() >= E.outT || pos() < E.inT - 0.5)) seek(E.inT);
  drawHead();
  eachA(a => { if (a.readyState > 1 && !a.seeking && Math.abs(a.currentTime - V.currentTime) > 0.12) a.currentTime = V.currentTime; });
  E.raf = requestAnimationFrame(loop);
};
const playIcons = () => document.querySelectorAll('#hud-play i, #cut-play i');
/* Alt+Tab ou fenêtre réduite : pause, sauf si Clippy reste visible (autre écran, fenêtres côte à côte).
   Vérifié tant que ça joue : une fenêtre peut venir devant plus tard. */
let awayTimer = 0;
V.addEventListener('play', () => {
  clearInterval(awayTimer);
  awayTimer = setInterval(async () => {
    if (!document.hasFocus() && await invoke('covered').catch(() => false)) V.pause();
  }, 300);
});
for (const ev of ['pause', 'ended']) V.addEventListener(ev, () => clearInterval(awayTimer));
const togglePlay = () => { if (V.paused) V.play().catch(() => {}); else V.pause(); };
/* Un seul saut vidéo à la fois : pendant un glissé, seul le dernier temps demandé compte. Un saut par mouvement de souris
   annulait le précédent, et aucune image n'arrivait avant le lâcher. pos() = là où on va, sinon là où on est. */
const sk = { want: null, asked: 0, at: -1e9, rough: false, ready: false };
const pos = () => sk.want ?? V.currentTime;
function goSeek() {
  // Glissé sur une session : l'image clé d'avant (toutes les 2 s, voir -g dans recorder.rs) s'affiche sans décoder les suivantes.
  sk.asked = sk.rough ? Math.floor(sk.want / 2) * 2 : sk.want;
  V.currentTime = sk.asked;
}
function seek(t, rough = false) {
  t = clamp(t, 0, E.dur);
  sk.at = performance.now();
  sk.want = t;
  sk.rough = rough && S.list === 'sessions' && E.dur / tl.offsetWidth > 0.5; // zoomé, on vise l'image exacte
  if (sk.ready && !V.seeking) goSeek();
  drawHead();
}
// Jamais de saut avant la première image : l'index n'est pas lu, WebView2 relirait la vidéo depuis le début (1 Mo à la fois).
V.addEventListener('loadeddata', () => { sk.ready = true; if (sk.want != null) goSeek(); });
V.addEventListener('seeked', () => {
  if (sk.want == null) return;
  const next = sk.rough ? Math.floor(sk.want / 2) * 2 : sk.want;
  if (next !== sk.asked) goSeek();
  else if (!sk.rough) sk.want = null; // glissé en cours : la tête reste sous la souris, le lâcher fait le saut exact
});
V.addEventListener('play', () => { playIcons().forEach(i => { i.textContent = ''; }); cancelAnimationFrame(E.raf); loop(); });
for (const ev of ['pause', 'ended']) V.addEventListener(ev, () => { playIcons().forEach(i => { i.textContent = ''; }); cancelAnimationFrame(E.raf); drawHead(); });
V.addEventListener('seeked', () => { if (V.paused) drawHead(); });
V.addEventListener('click', () => { if (!E.cropOn) togglePlay(); });
for (const b of ['#hud-play', '#cut-play']) $(b).addEventListener('click', togglePlay);
for (const b of document.querySelectorAll('[data-skip]')) b.addEventListener('click', () => seek(pos() + +b.dataset.skip));
$('#vol').addEventListener('input', e => { V.volume = +e.target.value; });
$('#speed').addEventListener('change', e => { V.defaultPlaybackRate = V.playbackRate = +e.target.value; });

const ph = $('#tl-ph'), hudFill = $('#hud-fill'), hudTime = $('#hud-time');

/* Barre de lecture par-dessus la vidéo : visible au survol, s'efface après 2 s sans bouger pendant la lecture. */
let hudIdle = 0;
const wakeHud = () => {
  stage.classList.remove('idle');
  clearTimeout(hudIdle);
  hudIdle = setTimeout(() => { if (!V.paused) stage.classList.add('idle'); }, 2000);
};
stage.addEventListener('pointermove', wakeHud);
V.addEventListener('pause', wakeHud);
const hudBar = $('#hud-bar');
$('#hud-marks').addEventListener('pointerdown', e => {
  const d = e.target.closest('.hud-mk');
  if (!d) return;
  e.stopPropagation(); // sinon la barre déplace aussi la tête à l'endroit du clic
  jumpMarker(+d.dataset.t);
});
const hudSeek = e => { const r = hudBar.getBoundingClientRect(); seek(clamp((e.clientX - r.left) / r.width, 0, 1) * E.dur, true); };
hudBar.addEventListener('pointerdown', e => { hudBar.setPointerCapture(e.pointerId); hudSeek(e); });
hudBar.addEventListener('pointermove', e => { if (hudBar.hasPointerCapture(e.pointerId)) hudSeek(e); });
hudBar.addEventListener('lostpointercapture', () => seek(pos()));
let lastVol = 1;
$('#hud-mute').addEventListener('click', () => {
  const v = V.volume ? 0 : lastVol;
  if (V.volume) lastVol = V.volume;
  $('#vol').value = v;
  $('#vol').dispatchEvent(new Event('input'));
});
V.addEventListener('volumechange', () => { $('#hud-mute i').textContent = V.volume ? '\uE767' : '\uE74F'; });
const toggleFull = () => (document.fullscreenElement ? document.exitFullscreen() : stage.requestFullscreen()).catch(() => {});
$('#hud-full').addEventListener('click', toggleFull);
document.addEventListener('fullscreenchange', () => { $('#hud-full i').textContent = document.fullscreenElement ? '\uE73F' : '\uE740'; });
function drawHead() {
  const now = pos();
  ph.style.left = pct(now);
  if (E.dur) followHead();
  hudFill.style.width = pct(now);
  hudTime.textContent = `${fmtDur(now)} / ${fmtDur(E.dur)}`;
  // Current marker = last one at or before the playhead (jumps land 2 s before it).
  const ms = markers(), t = now + 2.5;
  let i = ms.length - 1;
  while (i >= 0 && ms[i] > t) i--;
  // Sur ce repère (de l'arrivée d'un saut à juste après lui) : « + Repère » devient « − Repère ».
  const here = i >= 0 && now <= ms[i] + 0.5 ? i : -1;
  if (here !== E.here) {
    E.here = here;
    $('#mk-add').textContent = here < 0 ? '+ Repère' : '− Repère';
    $('#mk-add').title = here < 0 ? 'Poser un repère ici (M)' : `Supprimer le repère ${here + 1} (M)`;
  }
  if (i === E.cur) return;
  E.cur = i;
  const rows = $('#mk-list').children;
  for (const r of rows) r.classList.toggle('on', +r.dataset.i === i);
  rows[i]?.scrollIntoView({ block: 'nearest' });
}

function drawRange() {
  $('#sel-reset').hidden = E.inT <= 0 && E.outT >= E.dur && !E.segs.length;
  const r = $('#tl-range');
  r.style.left = pct(E.inT);
  r.style.width = (E.dur ? (E.outT - E.inT) / E.dur * 100 : 0) + '%';
  $('#h-in').style.left = pct(E.inT);
  $('#h-out').style.left = pct(E.outT);
  for (const [id, t] of [['#in-t', E.inT], ['#out-t', E.outT]]) {
    $(id).style.width = fmtT(E.dur).length + 0.5 + 'ch'; // h:mm:ss.d tient sur une session longue
    if (document.activeElement !== $(id)) $(id).value = fmtT(t);
  }
  // Tout ce qui sera laissé de côté est assombri sur la bande d'images.
  $('#tl-dim').style.setProperty('--a', pct(E.inT));
  $('#tl-dim').style.setProperty('--b', pct(E.outT));
  $('#sel-t').textContent = '= ' + fmtT(E.outT - E.inT);
  r.dataset.d = fmtDur(E.outT - E.inT);
  const hs = $('#hud-sel');
  hs.style.left = pct(E.inT);
  hs.style.width = (E.dur ? (E.outT - E.inT) / E.dur * 100 : 0) + '%';
  drawOut();
}

/* Revoir la sélection en boucle (aperçu avant de créer le clip, comme Medal). */
function setLoop(on) {
  E.loopSel = on;
  $('#loop-sel').classList.toggle('on', on);
  $('#loop-sel').textContent = on ? '■ Arrêter' : '↻ Revoir';
  if (on) { seek(E.inT); V.play().catch(() => {}); }
}
$('#loop-sel').addEventListener('click', () => setLoop(!E.loopSel));

function drawMarks() {
  const box = $('#tl-marks'), hb = $('#hud-marks'), ms = markers();
  box.replaceChildren();
  hb.replaceChildren();
  $('.mknav').hidden = !ms.length;
  $('#mk-n').textContent = plural(ms.length, 'repère');
  $('#mk-list').innerHTML = ms.map((t, i) => `<div class="row" data-i="${i}"><span><b>${i + 1}</b> ${fmtDur(t)}</span><button class="x" title="Supprimer ce repère">✕</button></div>`).join('');
  E.cur = E.here = -2; // forces the highlight refresh in drawHead
  if (!E.dur) return;
  // Passages déjà clippés : un trait en bas de la frise.
  for (const [s, e] of E.m.clipped || []) {
    const x = document.createElement('div');
    x.className = 'tl-cl';
    x.title = 'Déjà clippé';
    x.style.left = pct(s);
    x.style.width = pct(e - s);
    box.append(x);
  }
  // Notés par le jeu : à part des repères (ni liste, ni N/P, ni compteur).
  for (const [t, kind] of E.m.events || []) {
    const b = document.createElement('button');
    b.className = 'ev ' + kind;
    b.tabIndex = -1;
    b.dataset.t = t;
    [b.textContent, b.title] = { kill: ['K', 'Kill'], death: ['D', 'Mort'], assist: ['A', 'Assistance'] }[kind];
    b.title += ` à ${fmtDur(t)}`;
    b.style.left = pct(t);
    box.append(b);
  }
  // Numérotés sur la frise dans le même ordre que la liste dessous.
  for (const [i, t] of ms.entries()) {
    const b = document.createElement('button');
    b.className = 'mk';
    b.dataset.t = t;
    b.dataset.n = i + 1;
    b.title = `${i + 1}. Repère à ${fmtDur(t)}`;
    b.style.left = pct(t); // CSSOM, allowed by the strict CSP (inline style attributes are not)
    box.append(b);
    const d = b.cloneNode();
    d.className = 'hud-mk';
    hb.append(d);
  }
}

function jumpMarker(t) {
  E.inT = Math.max(0, t - (S.cfg?.clipBefore ?? 30));
  E.outT = Math.min(E.dur, t + (S.cfg?.clipAfter ?? 10));
  seek(t - 2);
  drawRange();
}

// Next/prev relative to where a jump would land (marker − 2 s); P restarts the current marker first.
function stepMarker(dir) {
  const ms = markers(), t = pos();
  const m = dir > 0 ? ms.find(x => x - 2 > t + 0.3) : ms.findLast(x => x - 2 < t - 0.3);
  if (m != null) jumpMarker(m);
}

async function setMarkers(ms) {
  const m = E.m;
  ms = [...ms].sort((a, b) => a - b);
  if (!m || await call('set_markers', { path: m.path, markers: ms }) === undefined) return;
  m.markers = ms;
  if (E.m === m) { drawMarks(); drawHead(); }
  remember();
}
function toggleMarker() {
  drawHead(); // E.here à jour même juste après un déplacement
  if (E.here >= 0) setMarkers(markers().filter((_, i) => i !== E.here));
  else setMarkers([...markers(), Math.round(pos() * 10) / 10]);
}
$('#mk-prev').addEventListener('click', () => stepMarker(-1));
$('#mk-next').addEventListener('click', () => stepMarker(1));
$('#mk-add').addEventListener('click', toggleMarker);
$('#mk-list').addEventListener('click', e => {
  const r = e.target.closest('.row');
  if (!r) return;
  const k = markers()[+r.dataset.i];
  if (k == null) return;
  if (!e.target.closest('.x')) jumpMarker(k);
  else setMarkers(markers().filter(x => x !== k));
});

/* ---------- segments ---------- */
function drawSegs() {
  const n = E.segs.length;
  $('#seg-list').innerHTML = E.segs.map(([a, b], i) => `<div class="row" data-i="${i}"><span>${i + 1}. ${fmtT(a)} → ${fmtT(b)} (${nf.format(b - a)} s)</span><button class="x" title="Retirer">✕</button></div>`).join('');
  const box = $('#tl-segs');
  box.replaceChildren();
  if (E.dur) for (const [a, b] of E.segs) {
    const d = document.createElement('div');
    d.className = 'tl-seg';
    d.style.left = pct(a);
    d.style.width = (b - a) / E.dur * 100 + '%';
    box.append(d);
  }
  $('#merge-row').hidden = n < 2;
  drawRange(); // Réinitialiser, bouton et tailles dépendent aussi des segments
}
/* Bouton principal et tailles estimées : durée de la sélection, ou des segments.
   Seuls « Qualité d'origine » et « Léger » ont une taille honnête (≈ débit de la source × durée) ;
   « Compatible » (H.264 cq 21) dépasse la source d'un facteur inconnu, le GIF dépend trop de l'image. */
function drawOut() {
  const n = E.segs.length, d = n ? E.segs.reduce((s, [a, b]) => s + b - a, 0) : E.outT - E.inT;
  const rate = E.m?.duration ? E.m.size / E.m.duration : 0;
  for (const el of document.querySelectorAll('#modes .sz[data-k]')) el.textContent = rate && d > 0 ? '~' + fmtSize(rate * d) : '';
  $('#trim').hidden = S.list !== 'clips' || n > 1 || mode() === 'gif';
  if (E.exp == null) $('#export').textContent = n < 2 ? `Créer le ${mode() === 'gif' ? 'GIF' : 'clip'} · ${fmtDur(d)}`
    : $('#merge').checked ? `Créer 1 clip · ${fmtDur(d)}` : `Créer ${n} clips · ${fmtDur(d)}`;
}
function addSeg() {
  if (E.outT - E.inT < 0.1) return;
  E.segs.push([E.inT, E.outT]);
  E.segs.sort((x, y) => x[0] - y[0]);
  drawSegs();
}
$('#seg-add').addEventListener('click', addSeg);
$('#merge').addEventListener('change', drawSegs);
$('#seg-list').addEventListener('click', e => {
  const r = e.target.closest('.row');
  if (!r) return;
  const i = +r.dataset.i;
  if (e.target.closest('.x')) { E.segs.splice(i, 1); drawSegs(); return; }
  [E.inT, E.outT] = E.segs[i];
  seek(E.inT);
  drawRange();
});

/* Zoom de la frise : la frise s'élargit dans une zone qui défile, toutes les positions restent en %.
   Molette = zoom autour du curseur, Maj+molette (ou geste horizontal) = défiler. */
const tlScroll = $('#tl-scroll');
let tlZoom = 1;
function setZoom(z, x) {
  // Plafond : la forme d'onde est un <canvas>, limité à ~32 000 px de large.
  const max = Math.max(1, Math.min(80, 30000 / ((tlScroll.clientWidth || 1) * (devicePixelRatio || 1))));
  const at = (tlScroll.scrollLeft + x) / (tl.offsetWidth || 1);
  tlZoom = clamp(z, 1, max);
  tl.style.width = tlZoom * 100 + '%';
  tlScroll.scrollLeft = at * tl.offsetWidth - x;
  $('#tl-fit').hidden = tlZoom <= 1;
  tlScroll.classList.toggle('zoomed', tlZoom > 1);
}
$('#tl-fit').addEventListener('click', () => setZoom(1, 0));
tlScroll.addEventListener('wheel', e => {
  if (!E.dur || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return; // horizontal : défilement natif
  e.preventDefault();
  if (e.shiftKey) { tlScroll.scrollLeft += e.deltaY; return; }
  setZoom(tlZoom * Math.exp(-e.deltaY / 300), e.clientX - tlScroll.getBoundingClientRect().left);
  hover(e);
}, { passive: false });
tlScroll.addEventListener('scroll', drawWave, { passive: true });
tlScroll.addEventListener('scroll', filmLater, { passive: true }); // vignettes nouvellement visibles d'abord
// Zoomé : la frise suit la tête de lecture quand elle sort de la zone visible.
function followHead() {
  if (tlZoom <= 1 || E.drag) return;
  const x = pos() / E.dur * tl.offsetWidth, w = tlScroll.clientWidth, l = tlScroll.scrollLeft;
  if (x < l || x > l + w) tlScroll.scrollLeft = x - w * 0.1;
}

function tlMove(e) {
  const r = tl.getBoundingClientRect();
  const t = clamp((e.clientX - r.left) / r.width, 0, 1) * E.dur;
  if (E.drag === 'seek') { setLoop(false); seek(t, true); return; }
  if (E.drag === 'move') {
    // Toute la sélection glisse, sa durée ne change pas.
    if (Math.abs(e.clientX - E.grab.x) < 3 && !E.grab.moved) return;
    E.grab.moved = true;
    const len = E.outT - E.inT;
    E.inT = clamp(t - E.grab.off, 0, E.dur - len);
    E.outT = E.inT + len;
    return drawRange();
  }
  // La vidéo montre l'image de la coupe pendant qu'on tire la poignée.
  if (E.drag === 'in') seek(E.inT = Math.min(t, E.outT - 0.1), true);
  else seek(E.outT = Math.max(t, E.inT + 0.1), true);
  drawRange();
}
tl.addEventListener('pointerdown', e => {
  if (!E.dur) return;
  const mk = e.target.closest('.mk');
  if (mk) return jumpMarker(+mk.dataset.t);
  const ev = e.target.closest('.ev');
  if (ev) return seek(+ev.dataset.t - 2); // la sélection ne bouge pas
  // Sélection = toute la vidéo (rien de choisi) : glisser dedans fait défiler la lecture, comme avant.
  const whole = E.inT <= 0 && E.outT >= E.dur;
  E.drag = e.target.dataset.h || (e.target.id === 'tl-range' && !whole ? 'move' : 'seek');
  tl.setPointerCapture(e.pointerId);
  // Comme Medal : pause pendant qu'on fait glisser la tête, reprise au lâcher. Une poignée reste en pause sur la coupe, sauf en boucle.
  E.resume = !V.paused && (E.drag === 'seek' || (E.drag !== 'move' && E.loopSel));
  if (E.drag !== 'move') V.pause();
  if (E.drag === 'move') {
    const r = tl.getBoundingClientRect();
    E.grab = { x: e.clientX, off: (e.clientX - r.left) / r.width * E.dur - E.inT, moved: false };
    return;
  }
  tlMove(e);
});
tl.addEventListener('pointermove', e => { if (E.drag) tlMove(e); });
// Temps sous la souris, posé sur la bande d'images : au-dessus, il cacherait la durée de la sélection.
const hov = $('#tl-hov');
function hover(e) {
  const r = tl.getBoundingClientRect(), b = tlScroll.getBoundingClientRect(), x = clamp(e.clientX, Math.max(r.left, b.left), Math.min(r.right, b.right));
  hov.hidden = !E.dur;
  if (!E.dur) return;
  const t = (x - r.left) / r.width * E.dur;
  hov.textContent = E.dur / r.width < 0.5 ? fmtT(t) : fmtDur(t); // dixièmes seulement si un pixel est assez fin
  hov.style.left = x + 'px';
  hov.style.top = r.top + 12 + 'px';
}
tl.addEventListener('pointermove', hover);
tl.addEventListener('pointerleave', () => { hov.hidden = true; });
for (const ev of ['pointerup', 'pointercancel']) tl.addEventListener(ev, e => {
  // Simple clic dans la sélection (sans glisser) : déplace la tête de lecture, comme ailleurs sur la frise.
  if (ev === 'pointerup' && E.drag === 'move' && !E.grab.moved) { E.drag = 'seek'; tlMove(e); }
  if (E.drag && E.drag !== 'move') seek(pos()); // l'image exacte
  if (E.resume) V.play().catch(() => {});
  E.drag = null;
  E.resume = false;
});

$('#sel-reset').addEventListener('click', () => { E.inT = 0; E.outT = E.dur; E.segs = []; setLoop(false); drawRange(); drawSegs(); });

/* Annuler / refaire (Ctrl+Z, Ctrl+Y ou Ctrl+Maj+Z) : instantané de la sélection, des segments et des repères
   pris après chaque action (clic, glissé, touche), sans toucher à chaque endroit qui les modifie. */
const H = { past: [], future: [], cur: null };
const snapState = () => JSON.stringify({ i: E.inT, o: E.outT, s: E.segs, m: markers() });
function remember() {
  if (!E.m || E.drag) return;
  const s = snapState();
  if (s === H.cur) return;
  if (H.cur !== null) H.past.push(H.cur);
  if (H.past.length > 200) H.past.shift();
  H.cur = s;
  H.future = [];
}
function undo(redo) {
  const from = redo ? H.future : H.past, to = redo ? H.past : H.future;
  if (!from.length) return;
  to.push(H.cur);
  const s = from.pop(), o = JSON.parse(s);
  H.cur = s;
  E.inT = o.i; E.outT = o.o; E.segs = o.s;
  drawRange(); drawSegs();
  if (JSON.stringify(markers()) !== JSON.stringify(o.m)) setMarkers(o.m);
}
for (const ev of ['pointerup', 'keyup', 'click']) document.addEventListener(ev, () => { if (S.view === 'editor') setTimeout(remember); }, true);
document.addEventListener('keydown', e => {
  if (S.view !== 'editor' || !E.m || !e.ctrlKey || e.target.matches('input[type=text], input:not([type]), textarea')) return;
  const k = e.key.toLowerCase();
  if (k === 'z' || k === 'y') { e.preventDefault(); undo(k === 'y' || e.shiftKey); }
  else if (k === '0') { e.preventDefault(); setZoom(1, 0); }
});

document.addEventListener('keydown', e => {
  if (S.view !== 'editor' || !E.m || e.ctrlKey || e.altKey || e.metaKey || document.querySelector('dialog[open]')) return;
  if (e.target.matches('input[type=text], input:not([type]), textarea, select')) return;
  const t = pos(), step = 1 / 60;
  switch (e.key.toLowerCase()) {
    case ' ': case 'k': document.activeElement?.blur(); togglePlay(); break;
    // Comme Medal : flèches = 1 s, Maj+flèches = 1 image.
    case 'arrowleft': if (e.shiftKey) V.pause(); seek(t - (e.shiftKey ? step : 1)); break;
    case 'arrowright': if (e.shiftKey) V.pause(); seek(t + (e.shiftKey ? step : 1)); break;
    case 'j': seek(t - 10); break;
    case 'l': seek(t + 10); break;
    case ',': V.pause(); seek(t - step); break;
    case '.': V.pause(); seek(t + step); break;
    case 'i': setIn(t); break;
    case 'o': setOut(t); break;
    case 'n': stepMarker(1); break;
    case 'p': stepMarker(-1); break;
    case 'm': toggleMarker(); break;
    case 's': snap(); break;
    case 'enter': document.activeElement?.blur(); addSeg(); break; // preventDefault below also cancels a focused button's click
    case 'h': $('#help-dlg').showModal(); break;
    case 'f': toggleFull(); break;
    case 'r': setLoop(!E.loopSel); break;
    case 'f2': renameOpen(); break;
    case 'delete': deleteOpen(); break;
    default: return;
  }
  e.preventDefault();
});
$('#help').addEventListener('click', () => $('#help-dlg').showModal());
async function snap() {
  if (!E.m) return;
  const out = await call('snapshot', { path: E.m.path, t: pos(), crop: E.cropOn ? evenCrop() : null });
  if (out) toast(`Capture : ${out.split(/[\\/]/).pop()}`);
}
$('#snap').addEventListener('click', snap);

/* ---------- crop ---------- */
function layoutOv() {
  if (!E.cropOn || !V.videoWidth) return;
  const W = stage.clientWidth, H = stage.clientHeight;
  const s = Math.min(W / V.videoWidth, H / V.videoHeight); // object-fit: contain
  const w = V.videoWidth * s, h = V.videoHeight * s;
  Object.assign(ov.style, { left: (W - w) / 2 + 'px', top: (H - h) / 2 + 'px', width: w + 'px', height: h + 'px' });
}
new ResizeObserver(layoutOv).observe(stage);

function evenCrop() {
  const f = n => Math.floor(n / 2) * 2, c = E.crop; // even values for yuv420 encoders
  return { x: f(c.x), y: f(c.y), w: f(c.w), h: f(c.h) };
}

function drawCrop() {
  const c = E.crop, vw = V.videoWidth, vh = V.videoHeight;
  Object.assign(cropEl.style, {
    left: c.x / vw * 100 + '%', top: c.y / vh * 100 + '%', width: c.w / vw * 100 + '%', height: c.h / vh * 100 + '%',
  });
  const r = evenCrop();
  $('#crop-info').textContent = `${r.w} × ${r.h} px`;
}

function fitRatio() {
  const vw = V.videoWidth, vh = V.videoHeight, r = E.ratio;
  if (!r) { if (!E.crop) E.crop = { x: 0, y: 0, w: vw, h: vh }; return; }
  let w = vw, h = vw / r;
  if (h > vh) { h = vh; w = h * r; }
  E.crop = { x: (vw - w) / 2, y: (vh - h) / 2, w, h };
}

function setCrop(on) {
  E.cropOn = on && !!V.videoWidth && mode() !== 'copy';
  // Cadre en un seul sélecteur : « Aucun » (data-r vide) ou le format du recadrage.
  $('#ratios').value = E.cropOn ? String(E.ratio) : '';
  ov.hidden = !E.cropOn;
  if (!E.cropOn) { $('#crop-info').textContent = ''; return; }
  fitRatio();
  layoutOv();
  drawCrop();
}

$('#ratios').addEventListener('change', e => {
  const r = e.target.value;
  if (r === '') return setCrop(false);
  E.ratio = +r;
  E.crop = null;
  setCrop(true);
});

cropEl.addEventListener('pointerdown', e => {
  e.stopPropagation();
  cropEl.setPointerCapture(e.pointerId);
  const c = E.crop, k = e.target.dataset.c;
  // Corner drag keeps the opposite corner (anchor) fixed.
  E.cd = k ? { k, ax: k[1] === 'e' ? c.x : c.x + c.w, ay: k[0] === 's' ? c.y : c.y + c.h }
    : { px: e.clientX, py: e.clientY, x: c.x, y: c.y };
});
cropEl.addEventListener('pointermove', e => {
  const d = E.cd;
  if (!d) return;
  const r = ov.getBoundingClientRect(), vw = V.videoWidth, vh = V.videoHeight, s = r.width / vw, c = E.crop;
  if (!d.k) {
    c.x = clamp(d.x + (e.clientX - d.px) / s, 0, vw - c.w);
    c.y = clamp(d.y + (e.clientY - d.py) / s, 0, vh - c.h);
  } else {
    const sx = d.k[1] === 'e' ? 1 : -1, sy = d.k[0] === 's' ? 1 : -1;
    const px = (e.clientX - r.left) / s, py = (e.clientY - r.top) / s;
    let w = clamp(sx * (px - d.ax), 32, sx > 0 ? vw - d.ax : d.ax);
    let h = clamp(sy * (py - d.ay), 32, sy > 0 ? vh - d.ay : d.ay);
    if (E.ratio) { if (w / h > E.ratio) w = h * E.ratio; else h = w / E.ratio; }
    c.w = w; c.h = h;
    c.x = sx > 0 ? d.ax : d.ax - w;
    c.y = sy > 0 ? d.ay : d.ay - h;
  }
  drawCrop();
});
for (const ev of ['pointerup', 'pointercancel']) cropEl.addEventListener(ev, () => { E.cd = null; });

/* ---------- export ---------- */
const mode = () => $('input[name="mode"]:checked').value;
const onMode = () => {
  const copy = mode() === 'copy';
  localStorage.mode = mode(); // dernier format choisi, repris à l'ouverture
  $('#crop-row').classList.toggle('off', copy);
  $('#crop-row').title = copy ? 'Pas de recadrage en qualité d\'origine' : '';
  $('#tracks').classList.toggle('off', copy || mode() === 'gif');
  if (copy) setCrop(false);
  drawSegs();
};
$('#modes').addEventListener('change', onMode);
{ const r = $(`#modes input[value="${localStorage.mode}"]`); if (r) r.checked = true; onMode(); }

function exportArgs(m) {
  const n = E.segs.length;
  const ranges = n ? E.segs.map(s => [...s]) : [[E.inT, E.outT]];
  // null = piste « Tout » telle quelle ; sinon les pistes à mélanger [indice, volume, sans bruit].
  let tracks = null;
  const nt = m.tracks?.length || 0;
  if (nt > 1 && mode() !== 'copy' && (E.nr || m.tracks.some((l, i) => i && l && E.trVol[i] !== 1))) {
    tracks = [];
    for (let i = 1; i < nt; i++) if (E.trVol[i] > 0) tracks.push([i, E.trVol[i], E.nr && m.tracks[i] === 'Micro']);
  }
  let crop = null;
  if (E.cropOn) {
    crop = evenCrop();
    if (crop.w >= V.videoWidth - 1 && crop.h >= V.videoHeight - 1) crop = null;
  }
  return { src: m.path, ranges, merge: n > 1 && $('#merge').checked, crop, mode: mode(), name: $('#clip-name').value.trim(), tracks };
}
/* Pendant un export, le bouton principal montre l'avancement et sert à annuler (E.exp = % ou null). */
function drawExp(p) {
  const b = $('#export');
  E.exp = p;
  b.classList.toggle('exp', p != null);
  b.style.setProperty('--p', (p ?? 0) + '%');
  $('#trim').disabled = p != null;
  if (p != null) b.textContent = `Annuler · ${p} %`;
}
async function exportClip(args) {
  drawExp(0);
  const out = await call('export_clip', args);
  drawExp(null);
  drawOut();
  return out;
}
$('#export').addEventListener('click', async () => {
  if (E.exp != null) return call('cancel_export');
  const m = E.m, n = E.segs.length;
  if (!m || (!n && E.outT - E.inT < 0.1)) return;
  const args = exportArgs(m);
  const out = await exportClip(args);
  if (out) m.clipped = [...(m.clipped || []), ...args.ranges];
  if (out && E.m === m) { E.segs = []; drawMarks(); drawHead(); }
  drawSegs();
  if (out) {
    const k = out.length, s = k > 1 ? 's' : '', md = mode();
    // Un seul fichier tient dans le presse-papiers : le dernier créé.
    toast(md === 'gif' ? 'GIF copié : Ctrl+V pour le coller' : `${k} clip${s} créé${s}`);
    loadMedia();
  }
});

/* Découper sur place (le « Save » de Medal) : le clip coupé prend le nom, le favori et les repères de l'original. */
$('#trim').addEventListener('click', async () => {
  const m = E.m;
  if (!m || E.segs.length > 1) return;
  const args = exportArgs(m), [[s, end]] = args.ranges;
  if (s <= 0.05 && end >= E.dur - 0.05 && !args.crop && !args.tracks) return toast('La sélection couvre déjà tout le clip.');
  const out = await exportClip({ ...args, name: m.name });
  if (!out || E.m !== m) return;
  show(S.list); // libère le fichier avant de le déplacer
  const p = await call('replace_clip', { path: m.path, with: out[0], start: s, end });
  await loadMedia();
  const n = p && S.clips.find(x => x.path === p);
  if (n) { openEditor(n); toast('Clip découpé'); }
});

/* ---------- settings ---------- */
const F = $('#cfg');
// La qualité enregistrée (ex. 32) prend la place du choix le plus proche : enregistrer un autre réglage ne la change pas.
const setQual = v => {
  const r = [...F.elements.quality];
  r.forEach(x => { x.value = x.defaultValue; });
  const n = r.reduce((a, b) => (Math.abs(b.value - v) < Math.abs(a.value - v) ? b : a));
  n.value = v;
  n.checked = true;
};

function fillForm(c) {
  for (const [k, v] of Object.entries(c)) {
    const el = F.elements[k];
    if (!el || k === 'quality') continue;
    if (el.type === 'checkbox') el.checked = !!v;
    else el.value = Array.isArray(v) ? v.join('\n') : v ?? '';
  }
  setQual(c.quality);
  showVol();
  showDef();
}

const showVol = () => {
  const v = F.elements.soundVolume;
  v.disabled = !F.elements.sounds.checked;
  v.nextElementSibling.value = `${v.value} %`;
};

function readForm() {
  const c = { ...S.cfg };
  for (const el of F.elements) {
    const k = el.name, old = S.cfg[k];
    if (!k || (el.type === 'radio' && !el.checked)) continue;
    c[k] = el.type === 'checkbox' ? el.checked
      : Array.isArray(old) ? el.value.split(/\r?\n/).map(s => s.trim()).filter(Boolean)
      : typeof old === 'number' || el.type === 'number' ? Number(el.value)
      : el.value.trim();
  }
  return c;
}

// Raccourci refusé par Windows : signalé sur son champ.
const showTaken = keys => {
  for (const i of F.querySelectorAll('.hk')) {
    const bad = !!i.value && (keys || []).includes(i.value);
    i.classList.toggle('bad', bad);
    i.setAttribute('aria-invalid', bad);
    i.title = bad ? 'Déjà pris par un autre logiciel ou une autre action' : '';
  }
};
async function openSettings() {
  const [cfg, mics, def] = await Promise.all([call('get_config'), call('list_mics'), call('default_config')]);
  DEF = def || {};
  if (cfg) S.cfg = cfg;
  if (!S.cfg) return;
  const list = mics || [];
  if (S.cfg.mic && S.cfg.mic !== 'default' && !list.includes(S.cfg.mic)) list.push(S.cfg.mic);
  F.elements.mic.innerHTML = '<option value="">Aucun</option><option value="default">Micro par défaut de Windows</option>'
    + list.map(m => `<option value="${esc(m)}">${esc(m)}</option>`).join('');
  fillForm(S.cfg);
  showClipMode();
  showTaken(await call('taken_keys'));
  // Seulement ce que ce PC sait faire ; un choix qu'il n'a pas vaut Automatique, et c'est ce que fait l'enregistrement.
  const enc = F.elements.encoder, works = await call('list_encoders');
  if (!works) return;
  for (const o of enc.options) o.hidden = o.value !== 'auto' && !works.includes(o.value);
  if (enc.selectedOptions[0]?.hidden) enc.value = 'auto';
}

const showClipMode = () => {
  const ss = F.elements.clipMode.value === 'startstop';
  for (const el of F.querySelectorAll('.m-ss')) el.hidden = !ss;
  for (const el of F.querySelectorAll('.m-last')) el.hidden = ss;
};
for (const b of F.querySelectorAll('.hk-x')) {
  b.addEventListener('click', () => { b.nextElementSibling.value = ''; saveCfg(); });
  const r = document.createElement('button');
  Object.assign(r, { type: 'button', className: 'btn flat icon hk-def', innerHTML: '<i>&#xE7A7;</i>' });
  r.addEventListener('click', () => { const i = r.parentElement.querySelector('.hk'); i.value = DEF[i.name]; saveCfg(); });
  b.before(r);
}
// Retour à la touche d'origine, proposé seulement si elle a changé.
let DEF = {};
const showDef = () => {
  for (const r of F.querySelectorAll('.hk-def')) {
    const i = r.parentElement.querySelector('.hk'), d = DEF[i.name];
    r.hidden = !d || d === i.value;
    r.title = `Remettre ${d}`;
    r.setAttribute('aria-label', r.title);
  }
};

async function saveCfg() {
  if (!S.cfg) return;
  const c = await call('set_config', { config: readForm() });
  if (!c) return;
  S.cfg = c;
  fillForm(c);
  showClipMode();
  showHint();
  toast('Réglage enregistré');
}
F.addEventListener('submit', e => e.preventDefault());
$('#update').addEventListener('click', () => call('update'));
F.elements.soundVolume.addEventListener('input', showVol);
F.addEventListener('change', async e => {
  showClipMode();
  if (e.target.classList.contains('hk')) return;
  await saveCfg();
  if (e.target.name === 'soundVolume') call('test_sound');
});

// Hotkey capture: focus the field, press a combo.
for (const inp of F.querySelectorAll('.hk')) {
  inp.addEventListener('focus', () => { inp.dataset.old = inp.value; inp.value = ''; inp.placeholder = 'Appuie sur une touche…'; });
  const ph = inp.placeholder;
  inp.addEventListener('blur', () => { if (!inp.value) inp.value = inp.dataset.old || ''; inp.placeholder = ph; });
  inp.addEventListener('keydown', e => {
    if (e.key === 'Tab') return;
    e.preventDefault();
    if (e.key === 'Escape') return inp.blur();
    // Lettres : keyCode suit la disposition du clavier (AZERTY…), comme Windows ; e.code donnerait la touche QWERTY.
    const letter = e.keyCode >= 65 && e.keyCode <= 90 && String.fromCharCode(e.keyCode);
    const m = /^(?:(F(?:[1-9]|1\d|2[0-4]))|Digit(\d)|Numpad(\d))$/.exec(e.code);
    if (!letter && !m) return;
    setKey(inp, e, letter || m[1] || m[2] || 'Num' + m[3]);
  });
}
function setKey(inp, e, key) {
  const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win'].filter(Boolean);
  inp.value = [...mods, key].join('+');
  inp.blur();
  saveCfg();
}
// Molette et boutons latéraux de la souris, où que soit le curseur dans la fenêtre.
let swallow = false;
addEventListener('mousedown', e => {
  const inp = document.activeElement, key = { 1: 'Souris3', 3: 'Souris4', 4: 'Souris5' }[e.button];
  swallow = !!key && inp.classList.contains('hk');
  if (!swallow) return;
  e.preventDefault();
  setKey(inp, e, key);
}, true);
// Le relâchement du même bouton ferait « page précédente ».
addEventListener('mouseup', e => { if (swallow) { e.preventDefault(); swallow = false; } }, true);

/* ---------- init ---------- */
// Clic à côté d'une fenêtre de dialogue : la ferme, comme Échap (le fond compte comme la fenêtre elle-même, d'où le test de position).
for (const d of document.querySelectorAll('dialog')) d.addEventListener('click', e => {
  const r = d.getBoundingClientRect();
  if (e.target === d && (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom)) d.close();
});
for (const b of document.querySelectorAll('.nav')) b.addEventListener('click', () => show(b.dataset.view));
const showSec = id => {
  for (const f of F.querySelectorAll('fieldset')) f.hidden = f.id !== id;
  for (const b of $('#secs').children) { b.classList.toggle('on', b.dataset.sec === id); b.setAttribute('aria-pressed', b.dataset.sec === id); }
};
$('#secs').addEventListener('click', e => { const b = e.target.closest('[data-sec]'); if (b) showSec(b.dataset.sec); });
showSec('s-rec');

(async () => {
  S.cfg = await call('get_config') || null;
  showHint();
  applyStatus(await call('status'));
  await loadMedia();
  listen('media-changed', loadMediaSoon);
  listen('status', e => applyStatus(e.payload));
  listen('taken-keys', e => {
    showTaken(e.payload);
    if (e.payload.length) toast(`Raccourci déjà pris : ${e.payload.join(', ')}`, true);
  });
  listen('link-progress', ({ payload: [path, p] }) => { if (UP.has(path)) linkProgress(path, p); });
  listen('export-progress', e => { if (E.exp != null) drawExp(e.payload); });
  // « Ouvrir » sur le bandeau « Clip prêt » : le clip s'ouvre dans l'éditeur.
  const openAsked = async () => {
    const p = await call('take_open');
    if (!p) return;
    await loadMedia();
    const m = S.clips.find(x => x.path === p);
    if (m) { S.list = 'clips'; openEditor(m); }
  };
  listen('open-clip', openAsked);
  openAsked();
})();
