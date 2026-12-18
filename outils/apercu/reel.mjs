// node outils/apercu/reel.mjs <url> <out.png> [attente ms] [largeur] [hauteur] : capture en temps réel par le protocole DevTools.
// apercu.sh (--virtual-time-budget) fige le décodage vidéo : l'éditeur y reste noir, sans bande d'images. Ici la vidéo se décode.
// Lancer d'abord apercu.sh (il prépare out/), puis : node outils/apercu/reel.mjs "file:///C:/.../out/index.html#editor" out/reel.png 8000
import { spawn } from 'node:child_process';
import { writeFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
const [url, out, wait = 8000, w = 1440, h = 900] = process.argv.slice(2);
const port = 9333;
const p = spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', `--remote-debugging-port=${port}`, '--allow-file-access-from-files', `--window-size=${w},${h}`, `--user-data-dir=${mkdtempSync(join(tmpdir(), 'edg'))}`, 'about:blank']);
const sleep = ms => new Promise(r => setTimeout(r, ms));
let tabs;
for (let i = 0; i < 50; i++) { try { tabs = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); if (tabs.some(t => t.type === 'page')) break; } catch {} await sleep(200); }
const ws = new WebSocket(tabs.find(t => t.type === 'page').webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const pend = {};
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id && pend[m.id]) pend[m.id](m.result); };
const send = (method, params = {}) => new Promise(r => { pend[++id] = r; ws.send(JSON.stringify({ id, method, params })); });
await send('Emulation.setDeviceMetricsOverride', { width: +w, height: +h, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url });
await sleep(+wait);
// ACTIONS = [["click", sel] | ["type", texte] | ["key", "Enter"|"Escape"|"Tab"]], de vrais événements d'entrée.
for (const [k, v] of JSON.parse(process.env.ACTIONS || '[]')) {
  if (k === 'click') { const r = await send('Runtime.evaluate', { expression: `(() => { const b = document.querySelector(${JSON.stringify(v)}).getBoundingClientRect(); return [b.x + b.width / 2, b.y + b.height / 2]; })()`, returnByValue: true }); const [x, y] = r.result.value; for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 }); }
  if (k === 'type') await send('Input.insertText', { text: v });
  if (k === 'key') { const c = { Enter: 13, Escape: 27, Tab: 9 }[v]; for (const type of ['rawKeyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: v, code: v, windowsVirtualKeyCode: c, text: v === 'Enter' ? '\r' : undefined }); }
  await sleep(150);
}
const ev = process.env.EVAL; if (ev) { const r = await send('Runtime.evaluate', { expression: ev, awaitPromise: true, returnByValue: true }); console.log(JSON.stringify(r.result?.value ?? r)); await sleep(1500); }
const { data } = await send('Page.captureScreenshot', { format: 'png' });
writeFileSync(out, Buffer.from(data, 'base64'));
console.log(out);
p.kill();
process.exit(0);
