// The note above the tray, in the era Katsudō is showing: a break nudge, or a goal or limit reached.
// It never takes focus, and closes itself if ignored.
import { invoke } from '@tauri-apps/api/core';
import { watchPage } from '../problems';
import '@fontsource/ibm-plex-sans/400.css';
import '@fontsource/ibm-plex-sans/600.css';
import '@fontsource/ibm-plex-mono/500.css';
import '@fontsource/vt323/400.css';
import '@fontsource/press-start-2p/400.css';
import '@fontsource/orbitron/700.css';
import '@fontsource/shippori-mincho/latin-800.css';
import '@fontsource/shippori-mincho/latin-ext-800.css';
import '@fontsource/cinzel/latin-700.css';
import '@fontsource/cinzel/latin-ext-700.css';
import '@fontsource/special-elite/latin-400.css';
import '@fontsource/dela-gothic-one/latin-400.css';
import '@fontsource/dela-gothic-one/latin-ext-400.css';
import '@fontsource/bangers/latin-400.css';
import '@fontsource/bangers/latin-ext-400.css';
import '@fontsource/rajdhani/latin-700.css';
import '@fontsource/share-tech-mono/latin-400.css';
import '@fontsource/antonio/latin-700.css';
import '@fontsource/antonio/latin-ext-700.css';
import '@fontsource/major-mono-display/latin-400.css';
import '@fontsource/major-mono-display/latin-ext-400.css';
import '@fontsource/yuji-boku/latin-400.css';
import '@fontsource/yuji-boku/latin-ext-400.css';
import '../fonts/kanji/kanji.css';
import '../ds/tokens.css';
import '../ds/katsudo.css';
import '../themes/themes.css';
import './nudge.css';

interface Nudge { kind: string; name: string; minutes: number; secs: number; kpm: number; heavy: boolean; era: string }
const AUTO_CLOSE_MS = 45_000;

const duration = (s: number) => {
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h ? `${h}h ${String(m).padStart(2, '0')}m` : `${m} min`;
};
/** A goal's length in words: "45 min", "2 h", "1 h 30 min". */
const span = (minutes: number) => {
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return h ? (m ? `${h} h ${m} min` : `${h} h`) : `${m} min`;
};
// App and tag names are the user's own text; they go into the page as text, never as markup.
const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const respond = (action: string) => invoke('nudge_respond', { action });

/** Title, line under it, and the buttons (action, label), most likely first. */
function words(n: Nudge): [string, string, [string, string][]] {
  if (n.kind === 'goal') {
    return [`Goal reached: ${span(n.minutes)} of ${esc(n.name)}.`, `That's today's target, with ${duration(n.secs)} on the clock.`, [['ok', 'Nice']]];
  }
  if (n.kind === 'limit') {
    return [`That's your ${span(n.minutes)} of ${esc(n.name)} for today.`, `The limit you set. ${duration(n.secs)} so far.`, [['ok', 'Got it']]];
  }
  return [
    `You've been at it for ${duration(n.secs)}.`,
    n.heavy ? `Lots of typing, too: ${n.kpm} keys a minute. Rest your hands for a few minutes?` : 'Stand up, stretch, look at something far away?',
    [['break', 'Taking one'], ['snooze', 'Snooze 30 min'], ['today', 'Not today']],
  ];
}

async function main() {
  const n = await invoke<Nudge | null>('get_nudge');
  if (!n) return respond('ignored');
  document.documentElement.setAttribute('data-theme', n.era || 'dark');
  const root = document.getElementById('nudge')!;
  const [title, sub, buttons] = words(n);
  const style = ['kt-btn-primary', '', 'kt-btn-ghost'];
  root.innerHTML = `
    <span class="nudge-seal" aria-hidden="true"><span>活</span><span>動</span></span>
    <div class="nudge-text">
      <div id="nudge-title" class="nudge-title">${title}</div>
      <div class="nudge-sub">${sub}</div>
      <div class="nudge-actions">
        ${buttons.map(([a, label], i) => `<button class="kt-btn ${style[i]} kt-btn-sm" data-a="${a}">${label}</button>`).join('')}
      </div>
    </div>
    <div class="nudge-timer" aria-hidden="true"></div>`;
  root.querySelectorAll<HTMLButtonElement>('button').forEach((b) => b.addEventListener('click', () => respond(b.dataset.a!)));
  window.setTimeout(() => respond('ignored'), AUTO_CLOSE_MS);
  requestAnimationFrame(() => root.classList.add('is-in'));
}

watchPage();
window.addEventListener('contextmenu', (e) => e.preventDefault());
main();
