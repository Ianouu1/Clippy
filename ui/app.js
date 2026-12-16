'use strict';
const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = s => document.querySelector(s);

const S = { sessions: [], clips: [], list: 'clips', view: 'clips', q: '', cfg: null };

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

function ask(text) {
  const d = $('#modal');
  $('#modal-text').textContent = text;
  d.returnValue = '';
  d.showModal();
  return new Promise(res => d.addEventListener('close', () => res(d.returnValue === 'ok'), { once: true }));
}

/* ---------- navigation ---------- */
function show(view) {
  if (S.view === 'editor' && view !== 'editor') closeEditor();
  S.view = view;
  const isList = view === 'clips' || view === 'sessions';
  if (isList) S.list = view;
  $('#list').hidden = !isList;
  $('#editor').hidden = view !== 'editor';
  $('#settings').hidden = view !== 'settings';
  const navOn = view === 'editor' ? S.list : view;
  for (const b of document.querySelectorAll('.nav')) b.classList.toggle('on', b.dataset.view === navOn);
  if (isList) renderList();
  if (view === 'settings') openSettings();
}

/* ---------- lists ---------- */
const grid = $('#grid');

const card = (m, i) => `<article class="card${m.recording ? ' live' : ''}" data-i="${i}">
<div class="thumb">${m.thumb ? `<img src="${esc(convertFileSrc(m.thumb))}" loading="lazy" decoding="async" alt="">` : '<i class="ph">&#xE714;</i>'}
<span class="badge dur">${m.recording ? 'En cours…' : m.duration ? fmtDur(m.duration) : ''}</span>
${m.markers?.length ? `<span class="badge mk">${m.markers.length} repère${m.markers.length > 1 ? 's' : ''}</span>` : ''}</div>
<div class="meta"><div class="name" title="${esc(m.name)}">${esc(m.name)}</div>
<div class="sub">${esc(m.game || '—')} · ${fmtDate(m.modified)} · ${fmtSize(m.size)}</div></div>
${m.recording ? '' : '<div class="acts"><button data-act="rename" title="Renommer">&#xE70F;</button><button data-act="reveal" title="Ouvrir le dossier">&#xE838;</button><button data-act="delete" title="Supprimer">&#xE74D;</button></div>'}
</article>`;

function renderList() {
  const kind = S.list, items = S[kind], q = S.q.toLowerCase();
  $('#list-title').textContent = kind === 'clips' ? 'Clips' : 'Sessions';
  const n = items.length, total = items.reduce((a, m) => a + m.size, 0);
  $('#list-info').textContent = `${n} ${kind === 'clips' ? 'clip' : 'session'}${n > 1 ? 's' : ''} · ${fmtSize(total)}`;
  let html = '';
  items.forEach((m, i) => {
    if (!q || m.name.toLowerCase().includes(q) || (m.game || '').toLowerCase().includes(q)) html += card(m, i);
  });
  const empty = q ? 'Aucun résultat.' : kind === 'clips'
    ? `Aucun clip pour l'instant. ${S.cfg?.markerHotkey ? `Appuie sur ${esc(S.cfg.markerHotkey)} en jeu pour poser un repère, puis découpe-le depuis Sessions.` : ''}`
    : 'Aucune session enregistrée.';
  grid.innerHTML = html || `<div class="empty">${empty}</div>`;
}

let mediaTimer = 0;
async function loadMedia() {
  const r = await call('list_media');
  if (!r) return;
  S.sessions = r.sessions || [];
  S.clips = r.clips || [];
  if (S.view === 'clips' || S.view === 'sessions') renderList();
}
const loadMediaSoon = () => { clearTimeout(mediaTimer); mediaTimer = setTimeout(loadMedia, 250); };

grid.addEventListener('click', async e => {
  const el = e.target.closest('.card');
  if (!el || el.classList.contains('live') || e.target.tagName === 'INPUT') return;
  const m = S[S.list][el.dataset.i];
  const act = e.target.closest('[data-act]')?.dataset.act;
  if (act === 'reveal') call('reveal', { path: m.path });
  else if (act === 'rename') rename(el, m);
  else if (act === 'delete') {
    if (!await ask(`Supprimer « ${m.name} » ? Il ira dans la corbeille.`)) return;
    if (await call('delete_media', { path: m.path }) !== undefined) { toast('Supprimé'); loadMedia(); }
  } else openEditor(m);
});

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
  $('#rec-game').textContent = on ? (st.game || 'Enregistrement') + (st.manual ? ' (manuel)' : '') : 'Inactif';
  $('#rec-btn').textContent = on ? 'Arrêter' : 'Enregistrer';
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

const showHint = () => {
  const c = S.cfg || {};
  $('#hint').textContent = [['markerHotkey', 'marqueur'], ['clipHotkey', 'clip'], ['clipEndHotkey', 'fin de clip'], ['recordHotkey', 'enregistrer']]
    .filter(([k]) => c[k]).map(([k, l]) => `${c[k]} : ${l}`).join(' · ');
};

/* ---------- editor ---------- */
const V = $('#video'), tl = $('#tl'), stage = $('#stage'), ov = $('#ov'), cropEl = $('#crop');
const E = {
  m: null, dur: 0, inT: 0, outT: 0, raf: 0, drag: null, crop: null, ratio: 0, cropOn: false, cd: null,
  segs: [], trOn: [], aud: [], gen: 0, first: null, cur: -1,
};
const pct = t => (E.dur ? clamp(t / E.dur, 0, 1) * 100 : 0) + '%';
const markers = () => E.m?.markers || [];

function openEditor(m) {
  E.m = m;
  E.dur = m.duration || 0;
  E.inT = 0;
  E.outT = E.dur;
  E.crop = null;
  E.segs = [];
  E.first = m.markers?.length ? m.markers[0] : null;
  $('#ed-title').textContent = m.name;
  $('#ed-sub').textContent = `${m.game || '—'} · ${fmtDate(m.modified)} · ${fmtSize(m.size)}`;
  $('#clip-name').value = '';
  setCrop(false);
  show('editor');
  V.src = convertFileSrc(m.path);
  drawMarks();
  drawRange();
  drawSegs();
  drawHead();
  setupTracks(m);
}

function closeEditor() {
  E.m = null;
  E.gen++;
  cancelAnimationFrame(E.raf);
  V.pause();
  V.removeAttribute('src');
  V.load(); // frees the decoder
  for (const a of E.aud) { a.pause(); a.removeAttribute('src'); a.load(); }
  E.aud = [];
  V.muted = false;
}

$('#ed-back').addEventListener('click', () => show(S.list));

V.addEventListener('loadedmetadata', () => {
  if (Number.isFinite(V.duration) && V.duration > 0) {
    E.dur = V.duration;
    if (E.outT <= E.inT || E.outT > E.dur) E.outT = E.dur;
  }
  drawMarks();
  drawRange();
  drawSegs();
  if (E.first != null) { jumpMarker(E.first); E.first = null; }
  drawHead();
});
V.addEventListener('error', () => { if (E.m) toast('Impossible de lire cette vidéo.', true); });

/* Per-track preview: once extracted, the video is muted and one <audio> per track (1..n-1) follows it. */
function setupTracks(m) {
  const tr = m.tracks || [], on = tr.length > 1;
  E.trOn = tr.map(() => true);
  $('#tr-h').hidden = $('#tracks').hidden = !on;
  $('#tracks').innerHTML = on ? tr.slice(1).map((l, k) => `<button class="chip on" data-i="${k + 1}">${esc(l)}</button>`).join('') : '';
  if (!on) return;
  const gen = E.gen;
  call('audio_tracks', { path: m.path }).then(list => {
    if (gen !== E.gen || E.m !== m || !list || list.length < 2) return;
    E.aud = list.slice(1).map((t, k) => {
      const a = new Audio(convertFileSrc(t.path));
      a.preload = 'auto';
      a.muted = !E.trOn[k + 1];
      a.volume = V.volume;
      a.playbackRate = V.playbackRate;
      a.currentTime = V.currentTime;
      if (!V.paused) a.play().catch(() => {});
      return a;
    });
    V.muted = true;
  });
}
$('#tracks').addEventListener('click', e => {
  const b = e.target.closest('.chip');
  if (!b) return;
  const i = +b.dataset.i, on = E.trOn[i] = !E.trOn[i];
  b.classList.toggle('on', on);
  if (E.aud[i - 1]) E.aud[i - 1].muted = !on;
});
const eachA = f => { for (const a of E.aud) f(a); };
V.addEventListener('seeking', () => eachA(a => { a.currentTime = V.currentTime; }));
V.addEventListener('ratechange', () => eachA(a => { a.playbackRate = V.playbackRate; }));
V.addEventListener('volumechange', () => eachA(a => { a.volume = V.volume; }));
V.addEventListener('play', () => eachA(a => a.play().catch(() => {})));
for (const ev of ['pause', 'ended']) V.addEventListener(ev, () => eachA(a => a.pause()));

const loop = () => {
  drawHead();
  eachA(a => { if (!a.seeking && Math.abs(a.currentTime - V.currentTime) > 0.12) a.currentTime = V.currentTime; });
  E.raf = requestAnimationFrame(loop);
};
const togglePlay = () => { if (V.paused) V.play().catch(() => {}); else V.pause(); };
const seek = t => { V.currentTime = clamp(t, 0, E.dur); };
V.addEventListener('play', () => { $('#play i').textContent = ''; cancelAnimationFrame(E.raf); loop(); });
for (const ev of ['pause', 'ended']) V.addEventListener(ev, () => { $('#play i').textContent = ''; cancelAnimationFrame(E.raf); drawHead(); });
V.addEventListener('seeked', () => { if (V.paused) drawHead(); });
V.addEventListener('click', () => { if (!E.cropOn) togglePlay(); });
$('#play').addEventListener('click', togglePlay);
$('#vol').addEventListener('input', e => { V.volume = +e.target.value; });
$('#speed').addEventListener('change', e => { V.defaultPlaybackRate = V.playbackRate = +e.target.value; });

const ph = $('#tl-ph'), timeEl = $('#time');
function drawHead() {
  ph.style.left = pct(V.currentTime);
  timeEl.textContent = `${fmtT(V.currentTime)} / ${fmtT(E.dur)}`;
  // Current marker = last one at or before the playhead (jumps land 2 s before it).
  const ms = markers(), t = V.currentTime + 2.5;
  let i = ms.length - 1;
  while (i >= 0 && ms[i] > t) i--;
  if (i === E.cur) return;
  E.cur = i;
  const rows = $('#mk-list').children;
  for (const r of rows) r.classList.toggle('on', +r.dataset.i === i);
  rows[i]?.scrollIntoView({ block: 'nearest' });
}

function drawRange() {
  const r = $('#tl-range');
  r.style.left = pct(E.inT);
  r.style.width = (E.dur ? (E.outT - E.inT) / E.dur * 100 : 0) + '%';
  $('#h-in').style.left = pct(E.inT);
  $('#h-out').style.left = pct(E.outT);
  $('#in-t').textContent = fmtT(E.inT);
  $('#out-t').textContent = fmtT(E.outT);
  $('#sel-t').textContent = fmtT(E.outT - E.inT);
}

function drawMarks() {
  const box = $('#tl-marks'), ms = markers();
  box.replaceChildren();
  $('#mk-n').textContent = ms.length ? `(${ms.length})` : '';
  $('#mk-list').innerHTML = ms.map((t, i) => `<div class="row" data-i="${i}"><span>Repère ${i + 1} · ${fmtDur(t)}</span><button class="x" title="Supprimer">✕</button></div>`).join('')
    || '<div class="muted small">Aucun repère. M pour en poser un.</div>';
  E.cur = -2; // forces the highlight refresh in drawHead
  if (!E.dur) return;
  for (const t of ms) {
    const b = document.createElement('button');
    b.className = 'mk';
    b.dataset.t = t;
    b.title = `Repère à ${fmtDur(t)}`;
    b.style.left = pct(t); // CSSOM, allowed by the strict CSP (inline style attributes are not)
    box.append(b);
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
  const ms = markers(), t = V.currentTime;
  const m = dir > 0 ? ms.find(x => x - 2 > t + 0.3) : ms.findLast(x => x - 2 < t - 0.3);
  if (m != null) jumpMarker(m);
}

async function setMarkers(ms) {
  const m = E.m;
  ms = [...ms].sort((a, b) => a - b);
  if (!m || await call('set_markers', { path: m.path, markers: ms }) === undefined) return;
  m.markers = ms;
  if (E.m === m) { drawMarks(); drawHead(); }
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
  const i = +r.dataset.i;
  if (e.target.closest('.x')) setMarkers(markers().filter((_, j) => j !== i));
  else jumpMarker(markers()[i]);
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
  $('#export').textContent = n < 2 ? 'Créer le clip' : $('#merge').checked ? `Créer 1 clip (${n} segments)` : `Créer ${n} clips`;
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

function tlMove(e) {
  const r = tl.getBoundingClientRect();
  const t = clamp((e.clientX - r.left) / r.width, 0, 1) * E.dur;
  if (E.drag === 'seek') { V.currentTime = t; drawHead(); return; }
  if (E.drag === 'in') E.inT = Math.min(t, E.outT - 0.1);
  else E.outT = Math.max(t, E.inT + 0.1);
  drawRange();
}
tl.addEventListener('pointerdown', e => {
  if (!E.dur) return;
  const mk = e.target.closest('.mk');
  if (mk) return jumpMarker(+mk.dataset.t);
  E.drag = e.target.dataset.h || 'seek';
  tl.setPointerCapture(e.pointerId);
  tlMove(e);
});
tl.addEventListener('pointermove', e => { if (E.drag) tlMove(e); });
for (const ev of ['pointerup', 'pointercancel']) tl.addEventListener(ev, () => { E.drag = null; });

document.addEventListener('keydown', e => {
  if (S.view !== 'editor' || !E.m || e.ctrlKey || e.altKey || e.metaKey || document.querySelector('dialog[open]')) return;
  if (e.target.matches('input[type=text], input:not([type]), textarea, select')) return;
  const t = V.currentTime, step = 1 / 60;
  switch (e.key.toLowerCase()) {
    case ' ': case 'k': document.activeElement?.blur(); togglePlay(); break;
    case 'arrowleft': seek(t - 5); break;
    case 'arrowright': seek(t + 5); break;
    case 'j': seek(t - 10); break;
    case 'l': seek(t + 10); break;
    case ',': V.pause(); seek(t - step); break;
    case '.': V.pause(); seek(t + step); break;
    case 'i': E.inT = Math.min(t, E.outT - 0.1); drawRange(); break;
    case 'o': E.outT = Math.max(t, E.inT + 0.1); drawRange(); break;
    case 'n': stepMarker(1); break;
    case 'p': stepMarker(-1); break;
    case 'm': addMarker(); break;
    case 'enter': document.activeElement?.blur(); addSeg(); break; // preventDefault below also cancels a focused button's click
    case 'h': $('#help-dlg').showModal(); break;
    default: return;
  }
  e.preventDefault();
});
$('#help').addEventListener('click', () => $('#help-dlg').showModal());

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
  $('#crop-on').checked = E.cropOn;
  ov.hidden = !E.cropOn;
  if (!E.cropOn) { $('#crop-info').textContent = ''; return; }
  fitRatio();
  layoutOv();
  drawCrop();
}
$('#crop-on').addEventListener('change', e => setCrop(e.target.checked));

$('#ratios').addEventListener('click', e => {
  const b = e.target.closest('button');
  if (!b) return;
  for (const x of $('#ratios').children) x.classList.toggle('on', x === b);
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
const mode = () => $('#modes input:checked').value;
$('#modes').addEventListener('change', () => {
  const copy = mode() === 'copy';
  $('#crop-on').disabled = copy;
  $('#ratios').classList.toggle('off', copy);
  $('#tracks').classList.toggle('off', copy);
  if (copy) setCrop(false);
});

$('#export').addEventListener('click', async e => {
  const b = e.currentTarget, m = E.m, n = E.segs.length;
  const ranges = n ? E.segs.map(s => [...s]) : [[E.inT, E.outT]];
  if (!m || (!n && E.outT - E.inT < 0.1)) return;
  // null = backend default (full mix / all tracks); else the enabled tracks to mix.
  let tracks = null;
  const nt = m.tracks?.length || 0;
  if (nt > 1 && mode() !== 'copy') {
    const sel = [];
    for (let i = 1; i < nt; i++) if (E.trOn[i]) sel.push(i);
    if (sel.length < nt - 1) tracks = sel;
  }
  let crop = null;
  if (E.cropOn) {
    crop = evenCrop();
    if (crop.w >= V.videoWidth - 1 && crop.h >= V.videoHeight - 1) crop = null;
  }
  b.disabled = true;
  b.classList.add('busy');
  b.textContent = 'Création…';
  const out = await call('export_clip', {
    src: m.path, ranges, merge: n > 1 && $('#merge').checked, crop, mode: mode(), name: $('#clip-name').value.trim(), tracks,
  });
  b.disabled = false;
  b.classList.remove('busy');
  if (out && E.m === m) E.segs = [];
  drawSegs();
  if (out) {
    const k = out.length, s = k > 1 ? 's' : '';
    toast(`${k} clip${s} créé${s}`);
    loadMedia();
  }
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
for (const b of F.querySelectorAll('.hk-x')) b.addEventListener('click', () => { b.previousElementSibling.value = ''; });

F.addEventListener('submit', async e => {
  e.preventDefault();
  if (!S.cfg) return;
  const c = await call('set_config', { config: readForm() });
  if (!c) return;
  S.cfg = c;
  fillForm(c);
  showHint();
  toast('Réglages enregistrés');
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
    const m = /^(?:(F(\d{1,2}))|Key([A-Z])|Digit(\d)|Numpad(\d))$/.exec(e.code);
    if (!m || (m[2] && (+m[2] < 1 || +m[2] > 24))) return;
    if (m[5]) m[1] = 'Num' + m[5];
    const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win'].filter(Boolean);
    inp.value = [...mods, m[1] || m[3] || m[4]].join('+');
    inp.blur();
  });
}

/* ---------- init ---------- */
for (const b of document.querySelectorAll('.nav')) b.addEventListener('click', () => show(b.dataset.view));

(async () => {
  S.cfg = await call('get_config') || null;
  showHint();
  applyStatus(await call('status'));
  await loadMedia();
  listen('media-changed', loadMediaSoon);
  listen('status', e => applyStatus(e.payload));
})();
