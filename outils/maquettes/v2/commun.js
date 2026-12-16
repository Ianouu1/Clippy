// Maquettes : l'ancre de l'URL choisit l'état (#replie, #ouvert, #clips...), le bouton du haut replie le volet.
document.body.classList.add(...location.hash.slice(1).split(',').filter(Boolean));
document.getElementById('toggle').onclick = () =>
  document.body.classList.toggle(innerWidth < 960 ? 'ouvert' : 'replie');
// Activité sonore factice : des blocs pseudo-aléatoires mais stables d'une capture à l'autre.
document.querySelectorAll('.a[data-act]').forEach(el => {
  let [n, w, seed] = el.dataset.act.split(' ').map(Number);
  const rnd = () => (seed = (seed * 9301 + 49297) % 233280) / 233280;
  for (let i = 0; i < n; i++) {
    const b = document.createElement('i');
    b.style.left = (rnd() * 98).toFixed(1) + '%';
    b.style.width = Math.max(0.3, rnd() * w).toFixed(1) + '%';
    const m = (rnd() * 6).toFixed(0) + 'px'; b.style.top = m; b.style.bottom = m;
    el.append(b);
  }
});
