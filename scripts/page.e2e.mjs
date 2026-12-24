// The real app with a made-up history: Timeline while another day loads, and choosing a browser that is never recorded.
// On the desktop nobody sees: python -X utf8 Security/fast/desk.py --seconds 100 node 活動/scripts/page.e2e.mjs <katsudo.exe> <an empty folder> <katsudo.db from scripts/demo-data.py>
// KATSUDO_DEMO=1: nothing done on this PC is recorded. Never the installed copy or its data.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';

const [exe, work, demo] = process.argv.slice(2, 5).map((p) => path.resolve(p));
const data = path.join(work, 'data');
fs.mkdirSync(data, { recursive: true });
fs.copyFileSync(demo, path.join(data, 'katsudo.db'));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const ok = (name, good, more = '') => { if (!good) failed++; console.log(good ? 'ok  ' : 'FAIL', name, good ? '' : more); };
const limit = setTimeout(() => { console.log('FAIL it took too long'); child?.kill(); process.exit(1); }, 90000);

let child;
async function open() {
  const port = await new Promise((r) => { const s = net.createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
  child = spawn(exe, [], { stdio: 'ignore', env: { ...process.env, KATSUDO_DATA_DIR: data, KATSUDO_DEMO: '1', WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`, WEBVIEW2_USER_DATA_FOLDER: path.join(work, `webview-${port}`) } });
  const gone = new Promise((r) => child.on('exit', r));
  let ws, id = 0;
  const waiting = new Map();
  const send = (method, params = {}) => new Promise((resolve, reject) => {
    const me = ++id;
    const t = setTimeout(() => { waiting.delete(me); reject(new Error(`no answer to ${method}`)); }, 5000);
    waiting.set(me, (d) => { clearTimeout(t); resolve(d.result); });
    ws.send(JSON.stringify({ id: me, method, params }));
  });
  const js = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (!r) throw new Error(`no value: ${expression.slice(0, 80)}`);
    if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 300));
    return r.result.value;
  };
  // The first page is sometimes replaced while the window opens, so it is looked for until the app is in it.
  for (let i = 0; i < 200; i++) {
    try {
      const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((p) => p.type === 'page' && p.url.includes('tauri.localhost'));
      ws?.close();
      ws = new WebSocket(page.webSocketDebuggerUrl);
      await new Promise((r, no) => { ws.onopen = r; ws.onerror = no; });
      ws.onmessage = (m) => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d); waiting.delete(d.id); };
      if (await js("!!document.querySelector('.shell')")) {
        await wait(700);
        if (await js("!!document.querySelector('.shell')")) break;
      }
    } catch { /* not there yet */ }
    await wait(100);
  }
  const until = async (expression) => { for (let i = 0; i < 100; i++) { if (await js(`!!(${expression})`)) return true; await wait(50); } return false; };
  await js("window.dispatchEvent(new Event('pointerdown')); 1"); // the welcome
  await until("!document.querySelector('.welcome')");
  const go = (label) => js(`[...document.querySelectorAll('.kt-nav')].find((b) => b.textContent.includes('${label}')).click()`);
  return { js, until, go, send, close: async () => { child.kill(); await gone; ws.close(); await wait(200); } };
}

let a = await open();
await a.go('Timeline');
ok('Timeline shows today', await a.until("document.querySelector('.page h1') && document.querySelector('.page-head p')"));
// Looked at right after the click, before the numbers of the day before can be there.
const after = await a.js(`(async () => {
  const h = document.querySelector('.page h1').textContent;
  document.querySelector('[aria-label="Previous day"]').click();
  for (let i = 0; i < 50 && document.querySelector('.page h1').textContent === h; i++) await Promise.resolve();
  return { moved: document.querySelector('.page h1').textContent !== h, numbers: !!document.querySelector('.page-head p') };
})()`);
ok('the day before has no numbers of today while it loads', after.moved && !after.numbers, JSON.stringify(after));
ok('then its own', await a.until("!!document.querySelector('.page-head p')"));

await a.go('Settings');
const button = "document.querySelector('.never-list .kt-switch-track')";
ok('the browser of the history is offered', await a.until(`!!${button}`) && await a.js("document.querySelector('.never-list').innerText.includes('Firefox')"));
const on = `${button}.classList.contains('is-on')`;
ok('and off', !(await a.js(on)));
await a.js(`${button}.click(); 1`);
ok('turned on', await a.until(on));
await a.js("document.querySelector('.never-list').scrollIntoView({ block: 'center' }); 1");
await wait(400);
fs.writeFileSync(path.join(work, 'never recorded.png'), Buffer.from((await a.send('Page.captureScreenshot')).data, 'base64'));
await a.close();

a = await open();
await a.go('Settings');
ok('still on after a new start', await a.until(`!!${button} && ${on}`));
await a.js(`${button}.click(); 1`);
ok('and off again', await a.until(`!${on}`));
await a.close();
clearTimeout(limit);
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
