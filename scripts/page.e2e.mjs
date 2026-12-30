// The real app with a made-up history: Timeline while another day loads, choosing a browser that is never recorded,
// and every language: chosen, kept, and started with.
// On the desktop nobody sees: python -X utf8 Security/fast/desk.py --seconds 100 node 活動/scripts/page.e2e.mjs <katsudo.exe> <an empty folder> <katsudo.db from scripts/demo-data.py>
// KATSUDO_DEMO=1: nothing done on this PC is recorded. Never the installed copy or its data.
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { LANGS, table } from './words.mjs';

const [exe, work, demo] = process.argv.slice(2, 5).map((p) => path.resolve(p));
const data = path.join(work, 'data');
fs.mkdirSync(data, { recursive: true });
fs.copyFileSync(demo, path.join(data, 'katsudo.db'));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const ok = (name, good, more = '') => { if (!good) failed++; console.log(good ? 'ok  ' : 'FAIL', name, good ? '' : more); };
const limit = setTimeout(() => { console.log('FAIL it took too long'); child?.kill(); process.exit(1); }, 170000);

let child;
async function open(windows = 'en') {
  const port = await new Promise((r) => { const s = net.createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
  child = spawn(exe, [], { stdio: 'ignore', env: { ...process.env, KATSUDO_DATA_DIR: data, KATSUDO_DEMO: '1', KATSUDO_LANG: windows, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`, WEBVIEW2_USER_DATA_FOLDER: path.join(work, `webview-${port}`) } });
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

const picture = async (name) => fs.writeFileSync(path.join(work, `${name}.png`), Buffer.from((await a.send('Page.captureScreenshot')).data, 'base64'));
await a.go('Uptime');
ok('Uptime shows its five numbers', await a.until("document.querySelectorAll('.uptime-tile').length === 5"));
const tiles = await a.js("[...document.querySelectorAll('.uptime-tile')].map((t) => t.innerText.replace(/\\s+/g, ' '))");
ok('each of them known', tiles.every((t) => /\d/.test(t)), JSON.stringify(tiles));
ok('and the last starts', await a.until("document.querySelector('.split').innerText.includes('Fast Startup') && document.querySelector('.split').innerText.includes('Full start')"));
await a.until("document.querySelector('.split svg, .split .kt-cal')");
await wait(300);
await picture('uptime');

await a.go('Input');
ok('Input has the controller', await a.until("document.querySelector('.pad, .pad-list')"));
const pads = "[...document.querySelectorAll('.kt-panel')].find((p) => p.querySelector('[aria-label=\"Controller in one app\"]'))";
const kind = (name) => a.js(`[...${pads}.querySelectorAll('button')].find((b) => b.textContent.trim() === '${name}')?.click(); 1`);
await a.js("[...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Month')?.click(); 1");
await wait(500);
for (const [name, there, hint] of [['Xbox', ".pad [data-hint^='LT ·']", 'LT'], ['PlayStation', ".pad [data-hint^='Cross ·']", 'Cross'], ['Other', '.pad-list li', 'numbers']]) {
  await kind(name);
  ok(`a controller of kind ${name}: ${hint}`, await a.until(`document.querySelector("${there}")`));
  await a.js(`${pads}.scrollIntoView({ block: 'center' }); 1`);
  await wait(300);
  await picture(`controller ${name}`);
}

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

// What was recorded, to be the same after all the languages.
const recorded = () => {
  const db = new DatabaseSync(path.join(data, 'katsudo.db'), { readOnly: true });
  try {
    const names = db.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite%' AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name").all().map((r) => r.name);
    return JSON.stringify(names.filter((n) => n !== 'meta' && !n.startsWith('search')).map((n) => {
      // Every row and all that is in it, added up so that the order doesn't matter.
      let rows = 0, sum = 0n;
      for (const row of db.prepare(`SELECT * FROM "${n}"`).iterate()) {
        rows++;
        sum += createHash('md5').update(JSON.stringify(Object.values(row))).digest().readBigUInt64LE();
      }
      return [n, rows, String(sum)];
    }))
      + JSON.stringify(db.prepare('SELECT name FROM app ORDER BY id').all());
  } finally { db.close(); }
};
const before = recorded();
const said = (lang, key) => (lang === 'en' ? key : table(lang)[key]);
const shown = (lang, page) => `document.documentElement.lang.startsWith('${lang}') && ${page === 'Settings' ? `document.querySelector('.page h1')?.textContent === ${JSON.stringify(said(lang, page))}` : "document.querySelector('.page h1')"} && [...document.querySelectorAll('.kt-nav')].some((b) => b.textContent.includes(${JSON.stringify(said(lang, 'Timeline'))}))`;
const choose = (lang) => a.js(`(() => { const s = document.querySelector('#language'); Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(s, '${lang}'); s.dispatchEvent(new Event('change', { bubbles: true })); })()`);
// The page is loaded again in between, so a question can go unanswered.
const soon = async (expression) => { for (let i = 0; i < 100; i++) { try { if (await a.js(`!!(${expression})`)) return true; } catch { /* between two pages */ } await wait(50); } return false; };
for (const lang of [...LANGS, 'en', 'ko']) {
  await choose(lang);
  ok(`chosen in Settings: ${lang}`, await soon(shown(lang, 'Settings')) && await soon(`document.querySelector('#language')?.value === '${lang}'`));
}
await a.close();
a = await open('de');
ok('the choice is kept, whatever Windows speaks', await a.until(shown('ko', 'Today')));
await a.go(said('ko', 'Settings'));
await a.until("document.querySelector('#language')");
await choose('');
ok('and “Same as Windows” is Windows’ language', await soon(shown('de', 'Settings')));
await a.close();
for (const [windows, lang] of [['es-MX', 'es'], ['ru', 'ru'], ['zh-TW', 'zh'], ['ja', 'ja'], ['pt-BR', 'en']]) {
  a = await open(windows);
  ok(`Windows in ${windows}: Katsudō in ${lang}`, await a.until(shown(lang, 'Today')));
  await a.close();
}
ok('no language changed anything recorded', recorded() === before);
clearTimeout(limit);
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
