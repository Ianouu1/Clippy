// Bandeau en jeu : le contenu arrive de recorder.rs (overlay.rs) avant que la fenêtre soit amenée à l'écran.
const { invoke } = window.__TAURI__.core;
let path = '';
window.__TAURI__.event.listen('overlay', ({ payload: [kind, title, sub, p] }) => {
  path = p;
  document.getElementById('pill').className = 'pill ' + kind;
  document.getElementById('t').textContent = title;
  document.getElementById('s').textContent = sub;
});
// Boutons de « Clip prêt » : chaque action affiche son résultat dans le bandeau.
const note = (kind, title, sub = '') => invoke('overlay_note', { kind, title, sub });
document.querySelector('.acts').addEventListener('click', async e => {
  const act = e.target.closest('button')?.dataset.act, p = path;
  if (!act || !p) return;
  path = '';
  try {
    if (act === 'open') return await invoke('open_clip', { path: p });
    if (act === 'discord') {
      document.getElementById('t').textContent = 'Copie pour Discord…';
      await invoke('share_discord', { path: p });
      await note('clip', 'Copié pour Discord', 'Ctrl+V dans Discord');
    } else {
      await invoke('delete_media', { path: p });
      await note('end', 'Clip supprimé', 'Dans Supprimés récemment');
    }
  } catch (err) { note('end', 'Échec', String(err)); }
});
