// Bandeau en jeu : le contenu arrive de recorder.rs (overlay.rs) avant que la fenêtre soit amenée à l'écran.
window.__TAURI__.event.listen('overlay', ({ payload: [rec, title, sub] }) => {
  document.getElementById('pill').classList.toggle('end', !rec);
  document.getElementById('t').textContent = title;
  document.getElementById('s').textContent = sub;
});
