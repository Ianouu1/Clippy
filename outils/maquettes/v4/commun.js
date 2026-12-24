const DUREE = [12707, 5808, 6665, 2723, 4768];
const LOGO = '../../../src-tauri/icons/app.svg';
const hm = s => `${Math.floor(s / 3600)}:${String(Math.floor(s / 60) % 60).padStart(2, '0')}`;
const entete = on => document.querySelector('header').innerHTML = `<img src="${LOGO}" alt="Clippy">` + [['Sessions', 27], ['Clips', 9], ['Réglages', '']].map(([n, k]) => `<button class="tab${n === on ? ' on' : ''}">${n}<small>${k}</small></button>`).join('')
  + `<span class="g"></span><div class="etat"><span class="pt"></span>Attend un jeu</div><button style="align-self:center">Enregistrer</button>`;
const OUTILS = (droite = '') => `<button class="filtre on">Tous les jeux</button><button class="filtre">vodka</button><button class="filtre">ZeroParades</button><button class="filtre"><i class="star">&#xE735;</i> Favoris</button><span class="g"></span>${droite}<div class="cherche"><i>&#xE721;</i>Rechercher</div>`;
const DISQUE = '<div class="disque" title="Sessions, limite 150 Go"><span><b></b></span>83 sur 150 Go</div>';
/* <div class="bande" data-s="0" data-clips="0.1-0.14,…" data-rep="0.3"> */
for (const b of document.querySelectorAll('.bande')) {
  const s = +b.dataset.s, W = b.clientWidth, H = b.clientHeight, w = H * 214 / 120, n = Math.ceil(W / w);
  let c = ''; for (let k = 0; k < n; k++) c += `<span style="left:${k * w}px;width:${w + 1}px;background-image:url(img/bande${s + 1}.jpg);background-position:${-Math.min(23, Math.floor((k + .5) * w / W * 24)) * w}px 0"></span>`;
  const cl = (b.dataset.clips || '').split(',').filter(Boolean).map(x => x.split('-').map(Number));
  b.insertAdjacentHTML('afterbegin', `<div class="c nuit">${c}</div>` + cl.map(([a, z], i) => `<div class="c" style="clip-path:inset(0 ${100 - z * 100}% 0 ${a * 100}%)">${c}</div><div class="cl" style="left:${a * 100}%;width:${(z - a) * 100}%">${b.dataset.num === undefined ? '' : `<b>${i + 1}</b>`}</div>`).join('')
    + (b.dataset.rep || '').split(',').filter(Boolean).map(x => `<div class="rp" style="left:${x * 100}%"></div>`).join(''));
}
/* <canvas data-s data-clips> : niveau sonore réel, clips en clair */
for (const c of document.querySelectorAll('canvas')) {
  const W = c.width = c.clientWidth, H = c.height = +c.dataset.h, g = c.getContext('2d'), o = ONDES[+c.dataset.s], cl = (c.dataset.clips || '').split(',').filter(Boolean).map(x => x.split('-').map(Number));
  for (let x = 0; x < W; x += 3) { const v = Math.max(2, ((o[Math.floor(x / W * o.length)] / 255) ** 2.2) * H), on = cl.some(([a, z]) => x / W >= a && x / W <= z); g.fillStyle = on ? '#ecebe8' : c.dataset.fort ? '#7d7c79' : '#55565a'; g.fillRect(x, c.dataset.bas ? H - v : (H - v) / 2, 2, v); }
}
