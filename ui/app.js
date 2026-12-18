'use strict';
const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = s => document.querySelector(s);

const S = { sessions: [], clips: [], trash: [], list: 'clips', view: 'clips', q: '', cfg: null, sel: new Set(), selMode: false, vis: [], anchor: -1, game: null, favOnly: false };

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
  try { return await invoke(cmd, args); } catch (e) { toast(String(e), true); }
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
  const r = anchor.getBoundingClientRect(), w = menuEl.offsetWidth, h = menuEl.offsetHeight;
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
  if (!await ask(`Supprimer ${what} ? ${k === 1 ? 'Il ira' : 'Ils iront'} dans Supprimés récemment pendant 30 jours.`)) return false;
  const n = list.reduce((a, m) => a + (m.unclipped || 0), 0);
  if (!n) return true;
  const ses = list.filter(m => m.unclipped).length;
  return ask(`${n} repère${n > 1 ? 's' : ''} ${ses > 1 ? `dans ${ses} sessions ` : ''}n'${n > 1 ? 'ont' : 'a'} jamais été clippé${n > 1 ? 's' : ''}. Supprimer quand même ?`, 'Supprimer quand même');
}

/* ---------- navigation ---------- */
function show(view) {
  stopPreview();
  if (S.view === 'editor' && view !== 'editor') closeEditor();
  if (S.view === 'session' && view !== 'session') closeSession();
  S.view = view;
  const isList = view === 'clips' || view === 'sessions';
  if (isList && S.list !== view) clearSel();
  if (isList) S.list = view;
  $('#list').hidden = !isList;
  $('#editor').hidden = view !== 'editor';
  $('#settings').hidden = view !== 'settings';
  $('#trash').hidden = view !== 'trash';
  $('#session').hidden = view !== 'session';
  if (view === 'trash') renderTrash();
  const navOn = view === 'editor' ? S.list : view === 'trash' ? 'clips' : view === 'session' ? 'sessions' : view;
  for (const b of document.querySelectorAll('.nav')) b.classList.toggle('on', b.dataset.view === navOn);
  if (isList) renderList();
  if (view === 'settings') openSettings();
  renderSide();
}

/* ---------- lists ---------- */
const grid = $('#grid');

const card = (m, i, hero) => `<article class="card${hero ? ' hero' : ''}${m.recording ? ' live' : ''}${m.favorite ? ' fav' : ''}${S.sel.has(m.path) ? ' picked' : ''}" data-i="${i}">
<div class="thumb">${m.thumb ? `<img src="${esc(convertFileSrc(m.thumb))}" loading="lazy" decoding="async" alt="">` : '<i class="ph">&#xE714;</i>'}
<span class="badge dur">${m.recording ? '● REC' : m.duration ? fmtDur(m.duration) : ''}</span>
${m.favorite ? '<span class="badge fav" title="Favori">&#xE735;</span>' : ''}
${m.markers?.length ? `<span class="badge marks">${m.markers.length} repère${m.markers.length > 1 ? 's' : ''}</span>` : ''}</div>
<div class="meta"><div class="name" title="${esc(m.name)}">${esc(m.name)}</div>
<div class="sub">${S.list === 'clips' ? '' : `<b>${esc(m.game || '—')}</b>`}${fmtDate(m.modified)} · ${fmtSize(m.size)}</div></div>
${m.recording ? '' : `<button class="pick" data-act="pick" title="Sélectionner" aria-pressed="${S.sel.has(m.path)}"></button>
<div class="acts">${S.list === 'clips' ? '<button class="txt" data-act="discord" title="Copier pour Discord : Ctrl+V dans un salon">Discord</button>' : ''}<button data-act="fav" title="${m.favorite ? 'Retirer des favoris' : 'Favori : jamais supprimé automatiquement'}">${m.favorite ? '&#xE735;' : '&#xE734;'}</button><button data-act="more" title="Renommer, dossier, supprimer">&#xE712;</button></div>`}
</article>`;


const DAY = 86400000;
const dayLabel = t => {
  const d = new Date(t * 1000), today = new Date().setHours(0, 0, 0, 0), k = d.setHours(0, 0, 0, 0);
  if (k === today) return "Aujourd'hui";
  if (k === today - DAY) return 'Hier';
  return d.toLocaleDateString('fr-FR', { weekday: 'long', day: 'numeric', month: 'long' });
};

/* La partie (session) d'où vient un clip : retenue à l'export (from), sinon par l'heure pour les clips instantanés. */
function partOf(c) {
  if (c.from) return S.sessions.find(s => Math.abs(s.modified - c.from[0]) < 3) || null;
  return S.sessions.find(s => c.modified >= s.modified - (s.duration || 0) - 5 && (s.recording || c.modified <= s.modified + 180)) || null;
}
// Passage du clip dans sa partie, en secondes depuis le début de la session.
const spanIn = (c, s) => c.from ? [c.from[1], c.from[2]] : (e => [e - c.duration, e])(c.modified - (s.modified - (s.duration || 0)));
const lc = t => t.charAt(0).toLowerCase() + t.slice(1);
function groupHead(key, s, game, day, list) {
  const n = plural(list.length, 'clip');
  if (!s) return `<div class="part"><h4 class="day" data-g="${esc(key)}" title="Sélectionner ce groupe"><b>${esc(game)}</b> <span>${esc(lc(day))} · ${n}</span></h4></div>`;
  const d = s.duration || 0, start = s.modified - d;
  const marks = list.map(c => { const [a, b] = spanIn(c, s); return `<button class="pm" data-clip="${esc(c.path)}" title="${esc(c.name)}" style="--l:${clamp(a / (d || 1), 0, 1) * 100}%;--w:${clamp((b - a) / (d || 1), 0, 1) * 100}%"></button>`; }).join('');
  return `<div class="part"><h4 class="day" data-g="${esc(key)}" title="Sélectionner les clips de cette partie"><b>${esc(game)}</b> <span>${esc(lc(dayLabel(start)))} · ${hm(start)} – ${s.recording ? 'en cours' : hm(s.modified)} · ${n}</span></h4>
<span class="grow"></span>${s.recording ? '' : `<button class="btn flat" data-ses="${esc(s.path)}">Ouvrir la session</button>`}
<div class="strip">${marks}<small>${hm(start)}</small><small>${s.recording ? 'maintenant' : hm(s.modified)}</small></div></div>`;
}
function renderList() {
  stopPreview();
  const kind = S.list, items = S[kind], q = S.q.toLowerCase();
  const n = items.length, total = items.reduce((a, m) => a + m.size, 0);
  $('#list-title').textContent = kind === 'clips' ? 'Clips' : 'Sessions';
  $('#list-info').textContent = `${n} · ${fmtSize(total)}`;
  for (const c of $('#chips').children) c.classList.toggle('on', !!c.dataset.fav === S.favOnly);
  // Groupes dans l'ordre du plus récent : une partie (clips) ou un jour (sessions).
  const groups = new Map();
  items.forEach((m, i) => {
    if (q && !m.name.toLowerCase().includes(q) && !(m.game || '').toLowerCase().includes(q)) return;
    if (S.favOnly && !m.favorite) return;
    if (S.game && (m.game || '—') !== S.game) return;
    const s = kind === 'clips' ? partOf(m) : null, day = dayLabel(m.modified);
    const key = s ? 's:' + s.path : kind === 'clips' ? `d:${m.game || '—'}|${day}` : 'd:' + day;
    if (!groups.has(key)) groups.set(key, { s, game: m.game || '—', day, list: [] });
    groups.get(key).list.push(i);
  });
  let html = '';
  S.vis = [];
  S.groups = new Map();
  for (const [key, g] of groups) {
    S.groups.set(key, g.list.map(i => items[i].path));
    html += kind === 'clips' ? groupHead(key, g.s, g.game, g.day, g.list.map(i => items[i]))
      : `<h4 class="day" data-g="${esc(key)}" title="Sélectionner la journée">${esc(g.day)}</h4>`;
    for (const i of g.list) { S.vis.push(i); html += card(items[i], i, false); }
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
  const items = S.trash;
  $('#trash-info').textContent = `${items.length} · ${fmtSize(items.reduce((a, m) => a + m.size, 0))}`;
  $('#trash-empty').disabled = !items.length;
  trashGrid.innerHTML = items.map((m, i) => `<article class="card gone" data-i="${i}">
<div class="thumb">${m.thumb ? `<img src="${esc(convertFileSrc(m.thumb))}" loading="lazy" decoding="async" alt="">` : '<i class="ph">&#xE714;</i>'}
<span class="badge dur">${m.duration ? fmtDur(m.duration) : ''}</span></div>
<div class="meta"><div class="name" title="${esc(m.name)}">${esc(m.name)}</div>
<div class="sub"><b>${/[\\/]Sessions[\\/][^\\/]*$/.test(m.path) ? 'Session' : 'Clip'}</b>${m.deleted ? `encore ${daysLeft(m)} j` : ''} · ${fmtSize(m.size)}</div></div>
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
  if (S.view === 'clips' || S.view === 'sessions') renderList();
  if (S.view === 'trash') renderTrash();
  if (S.view === 'session') refreshSession();
  renderSide();
}

/* ---------- volet gauche : son contenu dépend de la page ---------- */
const pane = $('#pane');
const hm = t => { const x = new Date(t * 1000); return `${p2(x.getHours())}:${p2(x.getMinutes())}`; };
const plural = (n, w) => `${n} ${w}${n > 1 ? 's' : ''}`;
function paneRow(m, i) {
  const ses = S.list === 'sessions', mk = m.markers?.length || 0, d = m.duration || 0;
  const l2 = ses ? (m.recording ? `<span class="live-t">En cours</span> · depuis ${hm(m.modified - d)}` : `${hm(m.modified - d)} – ${hm(m.modified)} · ${fmtDur(d)}`)
    : `${fmtDur(d)} · ${hm(m.modified)}`;
  const l3 = mk ? plural(mk, 'repère') : ses ? 'aucun repère' : esc(m.game || '');
  return `<div class="s${(S.view === 'session' ? SV.m : E.m)?.path === m.path ? ' on' : ''}${m.recording ? ' live' : ''}" data-open="${i}">
<div class="im">${m.thumb ? `<img src="${esc(convertFileSrc(m.thumb))}" loading="lazy" decoding="async" alt="">` : ''}</div>
<div><div class="t"><span>${esc(ses && m.game && m.name.startsWith(m.game) ? m.game : m.name)}</span>${m.favorite ? '<span class="star">&#xE735;</span>' : ''}<span class="sz">${fmtSize(m.size)}</span></div>
<div class="d">${l2}</div><div class="d">${l3}</div></div></div>`;
}
function renderSide() {
  const v = S.view;
  const f = (attr, label, n, on) => `<div class="f${on ? ' on' : ''}${attr ? '' : ' static'}" ${attr}><span>${esc(label)}</span><span>${n ?? ''}</span></div>`;
  let h = '';
  if (v === 'settings') {
    h = '<h3>Réglages</h3>' + [...F.querySelectorAll('fieldset')].map(x => f(`data-sec="${x.id}"`, x.querySelector('legend').textContent)).join('');
  } else if (v === 'clips' || v === 'trash') {
    const games = new Map();
    for (const m of S.clips) games.set(m.game || '—', (games.get(m.game || '—') || 0) + 1);
    const size = l => l.reduce((a, m) => a + m.size, 0);
    // Jauge : sessions, clips et supprimés sur la limite des sessions (ou le total s'il la dépasse).
    const [ss, cs, ts] = [size(S.sessions), size(S.clips), size(S.trash)], lim = (S.cfg?.maxStorageGb || 0) * 2 ** 30;
    const tot = Math.max(lim, ss + cs + ts, 1), w = b => `style="width:${b / tot * 100}%"`;
    h = '<h3>Jeux</h3>' + f('data-filter=""', 'Tous', S.clips.length, v === 'clips' && !S.game)
      + [...games].sort((a, b) => b[1] - a[1]).map(([g, n]) => f(`data-filter="g:${esc(g)}"`, g, n, S.game === g)).join('')
      + `<h3>Disque</h3><div class="store" title="Au-delà de la limite, les sessions les plus anciennes sont supprimées (sauf les favoris)">
<div class="gauge"><i class="g-s" ${w(ss)}></i><i class="g-c" ${w(cs)}></i><i class="g-t" ${w(ts)}></i></div>
<div class="legend"><span><i class="g-s"></i>Sessions ${fmtSize(ss)}</span><span><i class="g-c"></i>Clips ${fmtSize(cs)}</span></div>
<div class="legend m">${lim ? `<span>Limite des sessions ${S.cfg.maxStorageGb} Go</span>` : ''}</div></div>`
      + f('data-trash="1"', 'Supprimés récemment', S.trash.length ? fmtSize(ts) : '', v === 'trash');
  } else {
    const items = S[S.list];
    h = f('data-all="1"', S.list === 'sessions' ? 'Toutes les sessions' : 'Tous les clips', items.length, v === S.list);
    let day = '';
    items.forEach((m, i) => {
      const d = dayLabel(m.modified);
      if (d !== day) { day = d; h += `<h3>${esc(d)}</h3>`; }
      h += paneRow(m, i);
    });
  }
  pane.innerHTML = h;
}
pane.addEventListener('click', e => {
  const t = e.target.closest('[data-open], [data-filter], [data-sec], [data-all], [data-trash]');
  if (!t) return;
  if (t.dataset.open != null) {
    const m = S[S.list][t.dataset.open];
    if (!m || m.recording) return;
    if (S.list === 'sessions') openSession(m); else openEditor(m);
  } else if (t.dataset.all) show(S.list);
  else if (t.dataset.trash) show('trash');
  else if (t.dataset.sec) document.getElementById(t.dataset.sec).scrollIntoView({ block: 'start' });
  else {
    const k = t.dataset.filter;
    S.game = k.startsWith('g:') ? k.slice(2) : null;
    if (S.view !== 'clips') show('clips'); else { renderList(); renderSide(); }
  }
  if (innerWidth < 960) document.body.classList.remove('ouvert');
});
const togglePane = () => {
  const k = innerWidth < 960 ? 'ouvert' : 'replie';
  const on = document.body.classList.toggle(k);
  if (k === 'replie') localStorage.setItem('replie', on ? '1' : '');
};
if (localStorage.getItem('replie')) document.body.classList.add('replie');
$('#toggle').addEventListener('click', togglePane);
document.addEventListener('keydown', e => { if (e.ctrlKey && e.key.toLowerCase() === 'b') { togglePane(); e.preventDefault(); } });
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
  const ses = e.target.closest('[data-ses]'), pm = e.target.closest('[data-clip]');
  if (ses) { const s = S.sessions.find(x => x.path === ses.dataset.ses); if (s) openSession(s); return; }
  if (pm) { const c = S.clips.find(x => x.path === pm.dataset.clip); if (c) openEditor(c); return; }
  const el = e.target.closest('.card');
  if (!el || el.classList.contains('live') || e.target.tagName === 'INPUT') return;
  const m = S[S.list][el.dataset.i];
  const act = e.target.closest('[data-act]')?.dataset.act;
  if (act === 'pick' || e.ctrlKey || e.shiftKey || ((S.selMode || S.sel.size) && !act)) pick(+el.dataset.i, e.shiftKey);
  else if (act === 'fav') { if (await call('set_favorite', { path: m.path, on: !m.favorite }) !== undefined) loadMedia(); }
  else if (act === 'reveal') call('reveal', { path: m.path });
  else if (act === 'discord') shareCard(el, m);
  else if (act === 'more') menu(e.target.closest('button'), [
    ['Renommer', () => { stopPreview(); rename(el, m); }],
    ['Ouvrir le dossier', () => call('reveal', { path: m.path })],
    ['Supprimer', async () => {
      stopPreview(); // libère le fichier
      if (!await confirmDelete([m])) return;
      if (await call('delete_media', { path: m.path }) !== undefined) { toast('Supprimé'); loadMedia(); }
    }, 'danger'],
  ]);
  else if (S.list === 'sessions') openSession(m); else openEditor(m);
});

/* Copier pour Discord depuis la carte : l'état s'affiche sur la vignette, pas dans un coin de l'écran. */
async function shareCard(el, m) {
  const th = el.querySelector('.thumb'), note = document.createElement('span');
  note.className = 'note';
  note.innerHTML = '<b>Préparation pour Discord…</b>';
  th.append(note);
  const ok = await call('share_discord', { path: m.path }) !== undefined;
  if (!ok) return note.remove();
  note.firstChild.textContent = 'Copié · Ctrl+V dans Discord';
  note.classList.add('done');
  setTimeout(() => note.remove(), 2500);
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
$('#chips').addEventListener('click', e => { const c = e.target.closest('.chip'); if (!c) return; S.favOnly = !!c.dataset.fav; renderList(); });

/* ---------- recording status ---------- */
let clock = 0;
function applyStatus(st) {
  const on = !!st?.recording;
  $('#rec').classList.toggle('on', on);
  const paused = !on && st?.paused;
  $('#rec').classList.toggle('paused', !!paused);
  $('#rec-game').textContent = on ? (st.game || 'Enregistrement') + (st.manual ? ' (manuel)' : '') : paused ? `${st.paused} en pause` : 'En veille · attend un jeu';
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
  $('#rec').title = $('#hint').textContent = [['markerHotkey', 'marqueur'], ['clipHotkey', 'clip'], ['clipEndHotkey', 'fin de clip'], ['recordHotkey', 'enregistrer']]
    .filter(([k]) => c[k]).map(([k, l]) => `${c[k]} : ${l}`).join(' · ');
};

/* ---------- editor ---------- */
const V = $('#video'), tl = $('#tl'), stage = $('#stage'), ov = $('#ov'), cropEl = $('#crop');
const E = {
  m: null, dur: 0, inT: 0, outT: 0, raf: 0, drag: null, crop: null, ratio: 0, cropOn: false, cd: null,
  segs: [], trVol: [], aud: [], gen: 0, first: null, cur: -1, auto: [], peaks: null, peaksP: Promise.resolve(), tw: null,
};
const pct = t => (E.dur ? clamp(t / E.dur, 0, 1) * 100 : 0) + '%';
const markers = () => E.m?.markers || [];
// Repères manuels et automatiques (pics de son), triés : { t, a: automatique ? }
const marks = () => [...markers().map(t => ({ t, a: false })), ...E.auto.map(t => ({ t, a: true }))].sort((x, y) => x.t - y.t);

function openEditor(m) {
  if (S.view === 'editor') closeEditor(); // passage direct d'une vidéo à l'autre depuis le volet
  E.m = m;
  E.dur = m.duration || 0;
  E.inT = 0;
  E.outT = E.dur;
  E.crop = null;
  E.segs = [];
  E.first = m.markers?.length ? m.markers[0] : null;
  E.auto = [];
  E.peaks = null;
  setZoom(1, 0);
  Object.assign(H, { past: [], future: [], cur: null });
  $('#ed-title').textContent = m.name;
  $('#ed-sub').textContent = `${m.game || '—'} · ${fmtDate(m.modified)} · ${fmtSize(m.size)}`;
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
    E.peaks = w.peaks;
    E.auto = w.auto;
    H.cur = snapState(); // repères auto chargés : point de départ, pas une action à annuler
    drawWave();
    drawMarks();
    drawHead();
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
  $('#tl-split').textContent = `${trIdx().length} pistes ${on ? '▴' : '▾'}`;
}
$('#tl-split').addEventListener('click', () => { localStorage.split = localStorage.split === '1' ? '0' : '1'; setSplit(); drawWave(); });

// 0-255 = -60…0 dB ; le mélange se fait en amplitude, puis on revient à l'échelle en dB.
const amp = v => (v ? 10 ** ((v / 255 * 60 - 60) / 20) : 0);
const fromAmp = a => (a > 0.001 ? Math.max(0, Math.min(1, (20 * Math.log10(a) + 60) / 60)) : 0);
function bins(p, W) {
  const n = p.length, per = n / W, out = new Uint8Array(W);
  for (let x = 0; x < W; x++) {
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
function drawWave() {
  const [g, W, H] = canvas(wave);
  const ids = trIdx(), tw = E.tw && ids.every(i => E.tw[i]?.length) ? E.tw : null, split = tl.classList.contains('split');
  drawLanes(tw, ids, split);
  if (!W || !E.dur || split) return;
  const bs = tw && ids.map(i => bins(tw[i], W)), pk = !tw && E.peaks?.length && bins(E.peaks, W);
  if (!bs && !pk) return;
  g.fillStyle = '#ecebe84d';
  for (let x = 0; x < W; x++) {
    const v = bs ? fromAmp(bs.reduce((s, b, k) => s + amp(b[x]) * E.trVol[ids[k]], 0)) : pk[x] / 255, h = Math.max(1, v * H);
    g.fillRect(x, (H - h) / 2, 1, h);
  }
}

/* Bande d'images au-dessus de l'onde : vignettes 16:9 sur toute la largeur de la frise, prises par un second
   <video> (grabber) sans toucher au lecteur. Une vignette déjà prise dont le temps tombe dans la case resert
   (zoom, défilement) ; les cases visibles d'abord ; chaque nouveau dessin annule la génération précédente. */
const film = { el: $('#tl-film'), g: null, cache: new Map(), gen: 0, timer: 0 };
async function drawFilm() {
  const gen = ++film.gen, [g, W, H] = canvas(film.el);
  if (!W || !H || !E.dur || !film.g) return;
  const tw = Math.round(H * 16 / 9), per = E.dur * tw / W, n = Math.ceil(W / tw), have = [...film.cache.keys()], todo = [];
  for (let k = 0; k < n; k++) {
    const t = have.find(x => x >= k * per && x < (k + 1) * per);
    if (t != null) g.drawImage(film.cache.get(t), k * tw, 0, tw, H);
    else todo.push(k);
  }
  const mid = (tlScroll.scrollLeft + tlScroll.clientWidth / 2) / (tl.offsetWidth || 1) * W;
  todo.sort((a, b) => Math.abs((a + 0.5) * tw - mid) - Math.abs((b + 0.5) * tw - mid));
  const G = film.g, alive = () => gen === film.gen;
  for (const k of todo) {
    const t = Math.min((k + 0.5) * per, E.dur - 0.05), bm = await G.grab(t, tw, H, alive);
    if (!bm || film.g !== G) return; // annulé, éditeur fermé ou vidéo illisible
    film.cache.set(t, bm);
    if (alive()) g.drawImage(bm, k * tw, 0, tw, H);
  }
}
// Zoom (Ctrl+molette) et défilement : on redessine une fois le geste fini.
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
  const L = 24 * dpr, H = 20 * dpr, r = 4 * dpr;
  ids.forEach((i, k) => {
    const y0 = k * L + 2 * dpr, c = trColor(i), on = E.trVol[i] > 0;
    g.fillStyle = '#1d1e21';
    g.beginPath();
    g.roundRect(0, y0, W, H, r);
    g.fill();
    if (!tw) return;
    g.fillStyle = c + (on ? 'd9' : '33');
    const pad = 2 * dpr, hh = H - 2 * pad;
    bins(tw[i], W).forEach((v, x) => { const h = fromAmp(amp(v) * Math.max(E.trVol[i], 0.3)) * hh; if (h >= 1) g.fillRect(x, y0 + pad + (hh - h) / 2, 1, h); });
  });
}
new ResizeObserver(drawWave).observe(wave);

function closeEditor() {
  E.m = null;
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

// Une session ouverte dans l'éditeur revient à sa vue « moments ».
$('#ed-back').addEventListener('click', () => { if (S.list === 'sessions' && E.m) openSession(E.m); else show(S.list); });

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
    const t = V.currentTime;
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
  $('#ed-fav').title = on ? 'Retirer des favoris' : 'Favori';
};
$('#ed-fav').addEventListener('click', async () => {
  const m = E.m;
  if (!m || await call('set_favorite', { path: m.path, on: !m.favorite }) === undefined) return;
  m.favorite = !m.favorite;
  drawFav();
  renderSide();
});
async function deleteOpen() {
  const m = E.m;
  if (!m || !await confirmDelete([m])) return;
  show(S.list); // libère le fichier avant de le supprimer
  if (await call('delete_media', { path: m.path }) !== undefined) { toast('Supprimé'); loadMedia(); }
}
$('#ed-more').addEventListener('click', e => menu(e.currentTarget, [
  ['Renommer', renameOpen],
  ['Ouvrir le dossier', () => E.m && call('reveal', { path: E.m.path })],
  ['Supprimer', deleteOpen, 'danger'],
]));
// Début / Fin : boutons « ici » et champs au clavier (m:ss.d ou h:mm:ss.d, ou des secondes ; Entrée pour valider).
const setIn = t => { E.inT = clamp(t, 0, E.outT - 0.1); drawRange(); };
const setOut = t => { E.outT = clamp(t, E.inT + 0.1, E.dur); drawRange(); };
$('#set-in').addEventListener('click', e => { e.preventDefault(); setIn(V.currentTime); });
$('#set-out').addEventListener('click', e => { e.preventDefault(); setOut(V.currentTime); });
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
  $('#tracks').hidden = $('#tl-split').hidden = !on;
  $('#tracks').innerHTML = on ? tr.map((l, i) => i && l ? `<div class="head" data-i="${i}" tabindex="0" role="slider" aria-label="Volume ${esc(l)}" aria-valuemin="0" aria-valuemax="100" title="Glisser : volume · double-clic : 100 %"><button class="dot" title="Couper / remettre" tabindex="-1"></button><span class="nm">${esc(l)}</span><output></output></div>` : '').join('') : '';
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
      a.currentTime = V.currentTime;
      if (!V.paused) a.play().catch(() => {});
      return a;
    });
    V.muted = true;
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
const muteTrack = (h, i) => { if (E.trVol[i] > 0) { h.dataset.prev = E.trVol[i]; setVol(i, 0); } else setVol(i, +(h.dataset.prev || 1)); };
// En-tête = fader : on règle le volume en glissant dessus, la pastille coupe la piste.
$('#tracks').addEventListener('pointerdown', e => {
  const h = e.target.closest('.head');
  if (!h) return;
  const i = +h.dataset.i;
  if (e.target.closest('.dot')) { muteTrack(h, i); return; }
  const r = h.getBoundingClientRect(), x0 = e.clientX, v0 = E.trVol[i];
  h.setPointerCapture(e.pointerId);
  h.onpointermove = ev => setVol(i, v0 + (ev.clientX - x0) / r.width);
  h.onpointerup = h.onpointercancel = () => { h.onpointermove = null; };
});
$('#tracks').addEventListener('dblclick', e => { const h = e.target.closest('.head'); if (h && !e.target.closest('.dot')) setVol(+h.dataset.i, 1); });
$('#tracks').addEventListener('keydown', e => {
  const h = e.target.closest('.head'), d = { ArrowRight: 0.05, ArrowUp: 0.05, ArrowLeft: -0.05, ArrowDown: -0.05 }[e.key];
  if (!h || (d === undefined && e.key !== 'm')) return;
  e.preventDefault();
  e.stopPropagation(); // sinon les flèches déplacent aussi la lecture
  if (d === undefined) muteTrack(h, +h.dataset.i); else setVol(+h.dataset.i, E.trVol[+h.dataset.i] + d);
});
const eachA = f => { for (const a of E.aud) if (a) f(a); };
V.addEventListener('seeking', () => eachA(a => { a.currentTime = V.currentTime; }));
V.addEventListener('ratechange', () => eachA(a => { a.playbackRate = V.playbackRate; }));
V.addEventListener('volumechange', () => E.aud.forEach((a, k) => { if (a) a.volume = V.volume * E.trVol[k + 1]; }));
V.addEventListener('play', () => eachA(a => a.play().catch(() => {})));
for (const ev of ['pause', 'ended']) V.addEventListener(ev, () => eachA(a => a.pause()));

const loop = () => {
  if (E.loopSel && (V.currentTime >= E.outT || V.currentTime < E.inT - 0.5)) V.currentTime = E.inT;
  drawHead();
  eachA(a => { if (!a.seeking && Math.abs(a.currentTime - V.currentTime) > 0.12) a.currentTime = V.currentTime; });
  E.raf = requestAnimationFrame(loop);
};
const playIcons = () => document.querySelectorAll('#hud-play i');
const togglePlay = () => { if (V.paused) V.play().catch(() => {}); else V.pause(); };
const seek = t => { V.currentTime = clamp(t, 0, E.dur); };
V.addEventListener('play', () => { playIcons().forEach(i => { i.textContent = ''; }); cancelAnimationFrame(E.raf); loop(); });
for (const ev of ['pause', 'ended']) V.addEventListener(ev, () => { playIcons().forEach(i => { i.textContent = ''; }); cancelAnimationFrame(E.raf); drawHead(); });
V.addEventListener('seeked', () => { if (V.paused) drawHead(); });
V.addEventListener('click', () => { if (!E.cropOn) togglePlay(); });
$('#hud-play').addEventListener('click', togglePlay);
for (const b of document.querySelectorAll('[data-skip]')) b.addEventListener('click', () => seek(V.currentTime + +b.dataset.skip));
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
const hudSeek = e => { const r = hudBar.getBoundingClientRect(); seek(clamp((e.clientX - r.left) / r.width, 0, 1) * E.dur); };
hudBar.addEventListener('pointerdown', e => { hudBar.setPointerCapture(e.pointerId); hudSeek(e); });
hudBar.addEventListener('pointermove', e => { if (hudBar.hasPointerCapture(e.pointerId)) hudSeek(e); });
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
  ph.style.left = pct(V.currentTime);
  if (E.dur) followHead();
  hudFill.style.width = pct(V.currentTime);
  hudTime.textContent = `${fmtDur(V.currentTime)} / ${fmtDur(E.dur)}`;
  // Current marker = last one at or before the playhead (jumps land 2 s before it).
  const ms = marks(), t = V.currentTime + 2.5;
  let i = ms.length - 1;
  while (i >= 0 && ms[i].t > t) i--;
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
  if (on) { V.currentTime = E.inT; V.play().catch(() => {}); }
}
$('#loop-sel').addEventListener('click', () => setLoop(!E.loopSel));
/* Longueurs rapides : les N secondes avant la tête de lecture (les touches de clip de Medal font pareil). */
$('#quick').addEventListener('click', e => {
  const b = e.target.closest('[data-q]');
  if (!b || !E.dur) return;
  const t = V.currentTime > 1 ? V.currentTime : E.dur;
  E.inT = Math.max(0, t - +b.dataset.q);
  E.outT = Math.max(t, E.inT + 0.1);
  drawRange();
  setLoop(true);
});

function drawMarks() {
  const box = $('#tl-marks'), hb = $('#hud-marks'), ms = marks(), n = markers().length, na = E.auto.length;
  box.replaceChildren();
  hb.replaceChildren();
  $('#mk-n').textContent = ms.length ? plural(ms.length, 'repère') : 'aucun repère';
  $('#mk-n').title = na ? `${n} posé${n > 1 ? 's' : ''}, ${na} automatique${na > 1 ? 's' : ''} (pics de son, en bleu)` : '';
  $('#mk-list').innerHTML = ms.map(({ t, a }, i) => `<div class="row${a ? ' auto' : ''}" data-i="${i}"${a ? ' title="Repère automatique : pic de son"' : ''}><span><b>${i + 1}</b> ${fmtDur(t)}</span><button class="x" title="Supprimer ce repère">✕</button></div>`).join('');
  E.cur = -2; // forces the highlight refresh in drawHead
  if (!E.dur) return;
  // Numérotés sur la frise dans le même ordre que la liste dessous (jaune = posé, bleu = automatique).
  for (const [i, { t, a }] of ms.entries()) {
    const b = document.createElement('button');
    b.className = a ? 'mk auto' : 'mk';
    b.dataset.t = t;
    b.dataset.n = i + 1;
    b.title = `${i + 1}. ${a ? 'Pic de son' : 'Repère'} à ${fmtDur(t)}`;
    b.style.left = pct(t); // CSSOM, allowed by the strict CSP (inline style attributes are not)
    box.append(b);
    const d = b.cloneNode();
    d.className = a ? 'hud-mk auto' : 'hud-mk';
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
  const ms = marks().map(x => x.t), t = V.currentTime;
  const m = dir > 0 ? ms.find(x => x - 2 > t + 0.3) : ms.findLast(x => x - 2 < t - 0.3);
  if (m != null) jumpMarker(m);
}

async function setMarkers(ms, auto = null) {
  const m = E.m;
  ms = [...ms].sort((a, b) => a - b);
  if (!m || await call('set_markers', { path: m.path, markers: ms, auto }) === undefined) return;
  m.markers = ms;
  if (auto) E.auto = auto;
  if (E.m === m) { drawMarks(); drawHead(); }
  remember();
}
function addMarker() {
  const t = Math.round(V.currentTime * 10) / 10;
  if (!markers().some(x => Math.abs(x - t) < 0.5)) setMarkers([...markers(), t]);
}
$('#mk-prev').addEventListener('click', () => stepMarker(-1));
$('#mk-next').addEventListener('click', () => stepMarker(1));
$('#mk-add').addEventListener('click', addMarker);
$('#mk-list').addEventListener('click', e => {
  const r = e.target.closest('.row');
  if (!r) return;
  const k = marks()[+r.dataset.i];
  if (!k) return;
  if (!e.target.closest('.x')) jumpMarker(k.t);
  else if (k.a) setMarkers(markers(), E.auto.filter(x => x !== k.t));
  else setMarkers(markers().filter(x => x !== k.t));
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
  $('#export').textContent = n < 2 ? `Créer le ${mode() === 'gif' ? 'GIF' : 'clip'} · ${fmtDur(d)}`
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
   Comme Medal : Ctrl+molette = zoom autour du curseur, molette = défiler. */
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
  if (!E.dur || (!e.ctrlKey && tlZoom <= 1)) return; // pas zoomé : la molette fait défiler la page
  e.preventDefault();
  if (!e.ctrlKey) { tlScroll.scrollLeft += e.deltaX || e.deltaY; return; }
  setZoom(tlZoom * Math.exp(-e.deltaY / 300), e.clientX - tlScroll.getBoundingClientRect().left);
}, { passive: false });
tlScroll.addEventListener('scroll', filmLater, { passive: true }); // vignettes nouvellement visibles d'abord
// Zoomé : la frise suit la tête de lecture quand elle sort de la zone visible.
function followHead() {
  if (tlZoom <= 1 || E.drag) return;
  const x = V.currentTime / E.dur * tl.offsetWidth, w = tlScroll.clientWidth, l = tlScroll.scrollLeft;
  if (x < l || x > l + w) tlScroll.scrollLeft = x - w * 0.1;
}

function tlMove(e) {
  const r = tl.getBoundingClientRect();
  const t = clamp((e.clientX - r.left) / r.width, 0, 1) * E.dur;
  if (E.drag === 'seek') { setLoop(false); V.currentTime = t; drawHead(); return; }
  if (E.drag === 'move') {
    // Toute la sélection glisse, sa durée ne change pas.
    if (Math.abs(e.clientX - E.grab.x) < 3 && !E.grab.moved) return;
    E.grab.moved = true;
    const len = E.outT - E.inT;
    E.inT = clamp(t - E.grab.off, 0, E.dur - len);
    E.outT = E.inT + len;
    return drawRange();
  }
  if (E.drag === 'in') E.inT = Math.min(t, E.outT - 0.1);
  else E.outT = Math.max(t, E.inT + 0.1);
  drawRange();
}
tl.addEventListener('pointerdown', e => {
  if (!E.dur) return;
  const mk = e.target.closest('.mk');
  if (mk) return jumpMarker(+mk.dataset.t);
  // Sélection = toute la vidéo (rien de choisi) : glisser dedans fait défiler la lecture, comme avant.
  const whole = E.inT <= 0 && E.outT >= E.dur;
  E.drag = e.target.dataset.h || (e.target.id === 'tl-range' && !whole ? 'move' : 'seek');
  tl.setPointerCapture(e.pointerId);
  // Comme Medal : pause pendant qu'on fait glisser la tête, reprise au lâcher.
  E.resume = E.drag === 'seek' && !V.paused;
  if (E.resume) V.pause();
  if (E.drag === 'move') {
    const r = tl.getBoundingClientRect();
    E.grab = { x: e.clientX, off: (e.clientX - r.left) / r.width * E.dur - E.inT, moved: false };
    return;
  }
  tlMove(e);
});
tl.addEventListener('pointermove', e => { if (E.drag) tlMove(e); });
for (const ev of ['pointerup', 'pointercancel']) tl.addEventListener(ev, e => {
  // Simple clic dans la sélection (sans glisser) : déplace la tête de lecture, comme ailleurs sur la frise.
  if (ev === 'pointerup' && E.drag === 'move' && !E.grab.moved) { E.drag = 'seek'; tlMove(e); }
  if (E.resume) V.play().catch(() => {});
  E.drag = null;
  E.resume = false;
});

$('#sel-reset').addEventListener('click', () => { E.inT = 0; E.outT = E.dur; E.segs = []; setLoop(false); drawRange(); drawSegs(); });

/* Annuler / refaire (Ctrl+Z, Ctrl+Y ou Ctrl+Maj+Z) : instantané de la sélection, des segments et des repères
   pris après chaque action (clic, glissé, touche), sans toucher à chaque endroit qui les modifie. */
const H = { past: [], future: [], cur: null };
const snapState = () => JSON.stringify({ i: E.inT, o: E.outT, s: E.segs, m: markers(), a: E.auto });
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
  if (JSON.stringify(markers()) !== JSON.stringify(o.m) || JSON.stringify(E.auto) !== JSON.stringify(o.a)) setMarkers(o.m, o.a);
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
  const t = V.currentTime, step = 1 / 60;
  switch (e.key.toLowerCase()) {
    case ' ': case 'k': document.activeElement?.blur(); togglePlay(); break;
    // Comme Medal : flèches = 1 s, Maj+flèches = 1 image.
    case 'arrowleft': if (e.shiftKey) V.pause(); seek(t - (e.shiftKey ? step : 1)); break;
    case 'arrowright': if (e.shiftKey) V.pause(); seek(t + (e.shiftKey ? step : 1)); break;
    case 'j': seek(t - 10); break;
    case 'l': seek(t + 10); break;
    case ',': V.pause(); seek(t - step); break;
    case '.': V.pause(); seek(t + step); break;
    case 'i': E.inT = Math.min(t, E.outT - 0.1); drawRange(); break;
    case 'o': E.outT = Math.max(t, E.inT + 0.1); drawRange(); break;
    case 'n': stepMarker(1); break;
    case 'p': stepMarker(-1); break;
    case 'm': addMarker(); break;
    case 's': snap(); break;
    case 'enter': document.activeElement?.blur(); addSeg(); break; // preventDefault below also cancels a focused button's click
    case 'h': $('#help-dlg').showModal(); break;
    case 'f': toggleFull(); break;
    case 'r': setLoop(!E.loopSel); break;
    case 'f2': renameOpen(); break;
    default: return;
  }
  e.preventDefault();
});
$('#help').addEventListener('click', () => $('#help-dlg').showModal());
async function snap() {
  if (!E.m) return;
  const out = await call('snapshot', { path: E.m.path, t: V.currentTime, crop: E.cropOn ? evenCrop() : null });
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
  for (const x of $('#ratios').children) x.classList.toggle('on', x.dataset.r === (E.cropOn ? String(E.ratio) : ''));
  ov.hidden = !E.cropOn;
  if (!E.cropOn) { $('#crop-info').textContent = ''; return; }
  fitRatio();
  layoutOv();
  drawCrop();
}

$('#ratios').addEventListener('click', e => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.dataset.r === '') return setCrop(false);
  E.ratio = +b.dataset.r;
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
  // null = piste « Tout » telle quelle ; sinon les pistes à mélanger [indice, volume].
  let tracks = null;
  const nt = m.tracks?.length || 0;
  if (nt > 1 && mode() !== 'copy' && m.tracks.some((l, i) => i && l && E.trVol[i] !== 1)) {
    tracks = [];
    for (let i = 1; i < nt; i++) if (E.trVol[i] > 0) tracks.push([i, E.trVol[i]]);
  }
  let crop = null;
  if (E.cropOn) {
    crop = evenCrop();
    if (crop.w >= V.videoWidth - 1 && crop.h >= V.videoHeight - 1) crop = null;
  }
  return { src: m.path, ranges, merge: n > 1 && $('#merge').checked, crop, mode: mode(), name: $('#clip-name').value.trim(), tracks };
}
$('#export').addEventListener('click', async e => {
  const b = e.currentTarget, m = E.m, n = E.segs.length;
  if (!m || (!n && E.outT - E.inT < 0.1)) return;
  const args = exportArgs(m);
  b.disabled = true;
  b.classList.add('busy');
  b.textContent = 'Création…';
  const out = await call('export_clip', args);
  b.disabled = false;
  b.classList.remove('busy');
  if (out && E.m === m) E.segs = [];
  drawSegs();
  if (out) {
    const k = out.length, s = k > 1 ? 's' : '', md = mode();
    // Un seul fichier tient dans le presse-papiers : le dernier créé.
    toast(md === 'gif' ? 'GIF copié : Ctrl+V pour le coller' : `${k} clip${s} créé${s}`);
    loadMedia();
  }
});

/* Découper sur place (le « Save » de Medal) : le clip coupé prend le nom, le favori et les repères de l'original. */
$('#trim').addEventListener('click', async e => {
  const b = e.currentTarget, m = E.m;
  if (!m || E.segs.length > 1) return;
  const args = exportArgs(m), [[s, end]] = args.ranges;
  if (s <= 0.05 && end >= E.dur - 0.05 && !args.crop && !args.tracks) return toast('La sélection couvre déjà tout le clip.');
  b.disabled = true;
  b.classList.add('busy');
  const out = await call('export_clip', { ...args, name: m.name });
  b.disabled = false;
  b.classList.remove('busy');
  if (!out || E.m !== m) return;
  show(S.list); // libère le fichier avant de le déplacer
  const p = await call('replace_clip', { path: m.path, with: out[0], start: s, end });
  await loadMedia();
  const n = p && S.clips.find(x => x.path === p);
  if (n) { openEditor(n); toast('Clip découpé'); }
});

/* ---------- settings ---------- */
const F = $('#cfg');
const QUAL = [[22, 'max'], [27, 'haute'], [33, 'équilibrée'], [38, 'réduite'], [99, 'légère']];
const showQual = () => {
  const v = +F.elements.quality.value;
  $('#q-val').textContent = `· ${v} (${QUAL.find(([lim]) => v <= lim)[1]})`;
};
F.elements.quality.addEventListener('input', showQual);

function fillForm(c) {
  for (const [k, v] of Object.entries(c)) {
    const el = F.elements[k];
    if (!el) continue;
    if (el.type === 'checkbox') el.checked = !!v;
    else el.value = Array.isArray(v) ? v.join('\n') : v ?? '';
  }
  showQual();
}

function readForm() {
  const c = { ...S.cfg };
  for (const el of F.elements) {
    const k = el.name, old = S.cfg[k];
    if (!k) continue;
    c[k] = el.type === 'checkbox' ? el.checked
      : Array.isArray(old) ? el.value.split(/\r?\n/).map(s => s.trim()).filter(Boolean)
      : typeof old === 'number' || el.type === 'number' ? Number(el.value)
      : el.value.trim();
  }
  return c;
}

async function openSettings() {
  const [cfg, mics] = await Promise.all([call('get_config'), call('list_mics')]);
  if (cfg) S.cfg = cfg;
  if (!S.cfg) return;
  const list = mics || [];
  if (S.cfg.mic && S.cfg.mic !== 'default' && !list.includes(S.cfg.mic)) list.push(S.cfg.mic);
  F.elements.mic.innerHTML = '<option value="">Aucun</option><option value="default">Micro par défaut de Windows</option>'
    + list.map(m => `<option value="${esc(m)}">${esc(m)}</option>`).join('');
  fillForm(S.cfg);
  showClipMode();
}

const showClipMode = () => {
  const ss = F.elements.clipMode.value === 'startstop';
  for (const el of F.querySelectorAll('.m-ss')) el.hidden = !ss;
  for (const el of F.querySelectorAll('.m-last')) el.hidden = ss;
};
F.elements.clipMode.addEventListener('change', showClipMode);
for (const b of F.querySelectorAll('.hk-x')) b.addEventListener('click', () => { b.previousElementSibling.value = ''; saveCfg(); });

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
F.addEventListener('change', e => { if (!e.target.classList.contains('hk')) saveCfg(); });

// Hotkey capture: focus the field, press a combo.
for (const inp of F.querySelectorAll('.hk')) {
  inp.addEventListener('focus', () => { inp.dataset.old = inp.value; inp.value = ''; inp.placeholder = 'Appuie sur une touche…'; });
  const ph = inp.placeholder;
  inp.addEventListener('blur', () => { if (!inp.value) inp.value = inp.dataset.old || ''; inp.placeholder = ph; });
  inp.addEventListener('keydown', e => {
    if (e.key === 'Tab') return;
    e.preventDefault();
    if (e.key === 'Escape') return inp.blur();
    const m = /^(?:(F(\d{1,2}))|Key([A-Z])|Digit(\d)|Numpad(\d))$/.exec(e.code);
    if (!m || (m[2] && (+m[2] < 1 || +m[2] > 24))) return;
    if (m[5]) m[1] = 'Num' + m[5];
    const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win'].filter(Boolean);
    inp.value = [...mods, m[1] || m[3] || m[4]].join('+');
    inp.blur();
    saveCfg();
  });
}

/* ---------- session en moments : la partie en un coup d'œil, un clip par repère en un clic ---------- */
const SV = { m: null, peaks: null, auto: null, ms: [], g: null, shots: new Map(), gen: 0 };
const svGrid = $('#ses-grid');
const svLen = () => +localStorage.sesLen || 30;
const lenLabel = d => (d >= 60 ? `${d / 60} min` : `${d} s`);
const startOf = m => m.modified - (m.duration || 0);
// Repères posés et automatiques, triés : numérotés pareil sur la bande et sur les cartes.
const moments = m => [...(m.markers || []).map(t => ({ t, a: false })), ...(SV.auto || []).map(t => ({ t, a: true }))].sort((x, y) => x.t - y.t);
// Clip instantané pris en jeu pendant ce moment (il n'a pas de `from`) : retrouvé par l'heure.
const instantAt = (m, t) => { const at = startOf(m) + t; return S.clips.find(c => !c.from && c.game === m.game && at >= c.modified - c.duration - 6 && at <= c.modified + 1); };
const covered = (m, t) => (m.clipped || []).some(([s, e]) => t >= s - 1 && t <= e + 1) || !!instantAt(m, t);
const clipOf = (m, t) => S.clips.find(c => c.from && Math.abs(c.from[0] - m.modified) < 3 && t >= c.from[1] - 1 && t <= c.from[2] + 1) || instantAt(m, t);

function openSession(m) {
  m = S.sessions.find(x => x.path === m.path) || m;
  if (SV.m?.path !== m.path) { closeSession(); SV.peaks = SV.auto = null; SV.shots.clear(); }
  if (S.list !== 'sessions') clearSel();
  S.list = 'sessions';
  SV.m = m;
  show('session');
  drawSession();
  if (SV.peaks) return;
  const gen = ++SV.gen;
  call('waveform', { path: m.path }).then(w => {
    if (gen !== SV.gen || SV.m?.path !== m.path) return;
    SV.peaks = w?.peaks || [];
    SV.auto = w?.auto || [];
    drawSession();
  });
}
// En quittant la vue : la vidéo des vignettes lâche le fichier (éditeur, renommer, supprimer).
function closeSession() { SV.g?.close(); SV.g = null; SV.gen++; }
function refreshSession() {
  const m = SV.m && S.sessions.find(x => x.path === SV.m.path);
  if (!SV.m) return;
  if (!m) return show('sessions');
  SV.m = m;
  drawSession();
}

function drawSession() {
  const m = SV.m, d = m.duration || 0;
  $('#ses-title').textContent = m.game && m.name.startsWith(m.game) ? `${m.game} · ${dayLabel(m.modified).toLowerCase()}` : m.name;
  $('#ses-sub').textContent = `${hm(startOf(m))} – ${hm(m.modified)} · ${fmtDur(d)} · ${fmtSize(m.size)}`;
  drawKeep();
  drawBand();
  drawMoments();
}

/* Garder = favori : ni l'effacement après N jours ni la limite de place ne la touchent. */
function drawKeep() {
  const m = SV.m, days = S.cfg?.sessionMaxDays || 0, b = $('#ses-keep');
  const left = Math.ceil((m.modified + days * 86400 - Date.now() / 1000) / 86400);
  b.textContent = m.favorite ? '★ Gardée' : '☆ Garder';
  b.classList.toggle('on', !!m.favorite);
  $('#ses-left').textContent = days && !m.favorite ? (left > 0 ? `effacée dans ${left} j` : 'effacée au prochain nettoyage') : '';
  b.title = $('#ses-left').title = m.favorite
    ? "Gardée : jamais effacée automatiquement, ni après quelques jours ni quand la place manque. Cliquer pour ne plus la garder."
    : `${days ? `Les sessions sont effacées définitivement ${days} jours après la partie` : 'Les sessions les plus anciennes sont effacées quand la limite de place est atteinte'} (Réglages → Stockage), sauf celles qu'on garde. Les clips restent.`;
}

function drawBand() {
  const m = SV.m, d = m.duration || 0, pos = t => (d ? clamp(t / d, 0, 1) * 100 : 0) + '%';
  $('#ses-wait').hidden = !!SV.peaks;
  $('#ses-ruler').innerHTML = [0, 0.25, 0.5, 0.75, 1].map(f => `<span>${hm(startOf(m) + f * d)}</span>`).join('');
  // Positions par le CSSOM : la CSP refuse les attributs style.
  $('#ses-marks').replaceChildren(...moments(m).map(({ t, a }, i) => {
    const e = document.createElement('div');
    e.className = a ? 'sv-mk auto' : 'sv-mk';
    e.style.left = pos(t);
    e.innerHTML = `<b>${i + 1}</b>`;
    return e;
  }));
  $('#ses-clipped').replaceChildren(...(m.clipped || []).map(([s, e]) => {
    const x = document.createElement('div');
    x.className = 'sv-cl';
    x.style.left = pos(s);
    x.style.width = (d ? (e - s) / d * 100 : 0) + '%';
    return x;
  }));
  drawSesWave();
}
// Barres du niveau sonore, étalées entre le plus calme et le plus fort de la partie.
function drawSesWave() {
  const [g, W, H, dpr] = canvas($('#ses-wave'));
  if (!W || !SV.peaks?.length) return;
  const step = 4 * dpr, b = bins(SV.peaks, Math.floor(W / step));
  let lo = 255, hi = 0;
  for (const v of b) { lo = Math.min(lo, v); hi = Math.max(hi, v); }
  g.fillStyle = '#5a5c60';
  b.forEach((v, x) => { const h = (0.08 + 0.92 * (v - lo) / (hi - lo || 1)) * H; g.fillRect(x * step, H - h, 3 * dpr, h); });
}
new ResizeObserver(() => { if (S.view === 'session') drawSesWave(); }).observe($('#ses-wave'));

function drawMoments() {
  const m = SV.m, d = svLen(), ms = SV.ms = moments(m), hk = S.cfg?.markerHotkey;
  $('#ses-n').textContent = ms.length ? plural(ms.length, 'moment') : 'Aucun moment';
  for (const b of $('#ses-len').children) b.classList.toggle('on', +b.dataset.d === d);
  if (!ms.length) {
    svGrid.innerHTML = `<div class="empty">${!SV.auto ? 'Recherche des moments…' : `Aucun moment dans cette partie. ${hk ? `La prochaine fois, appuie sur ${esc(hk)} en jeu pour marquer une action à garder.` : 'Choisis une touche de repère dans Réglages → Raccourcis pour marquer les actions à garder.'}`}</div>`;
    return;
  }
  svGrid.innerHTML = ms.map(({ t, a }, i) => {
    const done = covered(m, t), c = done && clipOf(m, t);
    return `<article class="sv-mo${done ? ' done' : ''}" data-i="${i}">
<div class="thumb" data-act="see" title="Voir dans l'éditeur">${m.thumb ? `<img src="${esc(convertFileSrc(m.thumb))}" decoding="async" alt="">` : ''}<canvas width="320" height="180"></canvas>
<span class="badge sv-k${a ? ' auto' : ''}">${i + 1} · ${a ? 'son fort' : 'touche'}</span><span class="badge dur">${hm(startOf(m) + t)}</span></div>
<div class="r">${done ? `<span class="sv-done"${c ? ` data-clip="${esc(c.path)}" title="Ouvrir ce clip"` : ''}>Déjà clippé${c ? ` → <b>${esc(c.name)}</b>` : ''}</span>`
    : `<button class="btn primary" data-act="clip" title="Qualité d'origine, instantané">Clip ${lenLabel(d)}</button><button class="btn" data-act="see">Voir</button><span class="grow"></span><button class="btn flat icon" data-act="skip" title="Ignorer ce moment" aria-label="Ignorer ce moment"><i>&#xE711;</i></button>`}</div></article>`;
  }).join('');
  // Vignettes tirées de la vidéo, une à la fois, gardées pour les rendus suivants.
  const g = SV.g ||= grabber(convertFileSrc(m.path));
  for (const el of svGrid.children) {
    const t = ms[+el.dataset.i].t, cv = el.querySelector('canvas'), b = SV.shots.get(t);
    if (b) { cv.getContext('2d').drawImage(b, 0, 0, 320, 180); continue; }
    g.grab(t, 320, 180, () => SV.g === g && cv.isConnected).then(bm => {
      if (!bm) return;
      SV.shots.set(t, bm);
      if (cv.isConnected) cv.getContext('2d').drawImage(bm, 0, 0, 320, 180);
    });
  }
}

// Éditeur sur cette session : sur un repère (sélection autour, comme P/N), ou à un instant.
function editAt(t, marker) {
  openEditor(SV.m);
  if (marker) E.first = t;
  else if (t != null) { E.first = null; V.addEventListener('loadedmetadata', () => seek(t), { once: true }); }
}

/* Clip en un clic : qualité d'origine sans réencodage, la fin juste après le repère. */
async function clipMoment(m, t, b) {
  const d = svLen(), a = Math.min(S.cfg?.clipAfter ?? 5, d / 3);
  const range = [Math.max(0, t - d + a), Math.min(m.duration || t + a, t + a)];
  const x = new Date((startOf(m) + t) * 1000), name = `${m.game || 'Clip'} ${p2(x.getHours())}h${p2(x.getMinutes())}`;
  b.disabled = true;
  b.classList.add('busy');
  const out = await call('export_clip', { src: m.path, ranges: [range], merge: false, crop: null, mode: 'copy', name, tracks: null });
  b.disabled = false;
  b.classList.remove('busy');
  if (!out) return;
  m.clipped = [...(m.clipped || []), range];
  toast(`Clip créé : ${name}`);
  loadMedia();
}

svGrid.addEventListener('click', async e => {
  const m = SV.m, k = SV.ms[e.target.closest('.sv-mo')?.dataset.i];
  if (!m || !k) return;
  const link = e.target.closest('[data-clip]');
  if (link) {
    const c = S.clips.find(x => x.path === link.dataset.clip);
    if (c) { S.list = 'clips'; openEditor(c); }
    return;
  }
  const act = e.target.closest('[data-act]')?.dataset.act;
  if (act === 'see') editAt(k.t, true);
  else if (act === 'clip') clipMoment(m, k.t, e.target.closest('button'));
  else if (act === 'skip') {
    const auto = k.a ? SV.auto.filter(x => x !== k.t) : null, markers = k.a ? m.markers : m.markers.filter(x => x !== k.t);
    if (await call('set_markers', { path: m.path, markers, auto }) === undefined) return;
    m.markers = markers;
    if (auto) SV.auto = auto;
    drawSession();
    loadMedia();
  }
});
$('#ses-band').addEventListener('click', e => {
  const r = e.currentTarget.getBoundingClientRect();
  if (SV.m) editAt(clamp((e.clientX - r.left) / r.width, 0, 1) * (SV.m.duration || 0));
});
$('#ses-len').addEventListener('click', e => {
  const b = e.target.closest('[data-d]');
  if (!b) return;
  localStorage.sesLen = b.dataset.d;
  drawMoments();
});
$('#ses-open').addEventListener('click', () => SV.m && editAt());
$('#ses-keep').addEventListener('click', async () => {
  const m = SV.m;
  if (!m || await call('set_favorite', { path: m.path, on: !m.favorite }) === undefined) return;
  m.favorite = !m.favorite;
  drawKeep();
  renderSide();
});
$('#ses-more').addEventListener('click', e => {
  const m = SV.m;
  if (m) menu(e.currentTarget, [
    ['Renommer', renameSession],
    ['Ouvrir le dossier', () => call('reveal', { path: m.path })],
    ['Supprimer', async () => {
      if (!await confirmDelete([m])) return;
      closeSession(); // libère le fichier avant de le déplacer
      if (await call('delete_media', { path: m.path }) === undefined) return;
      toast('Supprimé');
      SV.m = null;
      show('sessions');
      loadMedia();
    }, 'danger'],
  ]);
});
function renameSession() {
  const m = SV.m, h = $('#ses-title'), inp = document.createElement('input');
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
    if (!ok || !v || v === m.name) return drawSession();
    closeSession(); // Windows refuse de renommer un fichier ouvert
    SV.m = null;
    const to = await call('rename_media', { path: m.path, newName: v });
    await loadMedia();
    const n = S.sessions.find(x => x.path === (to ?? m.path));
    if (to !== undefined) toast('Renommé');
    if (n) openSession(n); else show('sessions');
  };
  inp.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') finish(true);
    else if (e.key === 'Escape') finish(false);
  });
  inp.addEventListener('blur', () => finish(true));
}

/* ---------- init ---------- */
// Sessions ouvre directement la dernière session terminée, comme un lecteur ; « Toutes les sessions » dans le volet montre la grille.
for (const b of document.querySelectorAll('.nav')) b.addEventListener('click', () => {
  const m = b.dataset.view === 'sessions' && S.sessions.find(x => !x.recording);
  if (!m) return show(b.dataset.view);
  if (S.list !== 'sessions') clearSel();
  S.list = 'sessions';
  openSession(m);
});

(async () => {
  S.cfg = await call('get_config') || null;
  showHint();
  applyStatus(await call('status'));
  await loadMedia();
  listen('media-changed', loadMediaSoon);
  listen('status', e => applyStatus(e.payload));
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
