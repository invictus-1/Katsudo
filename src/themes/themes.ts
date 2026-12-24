import { t } from '../words';

export type ThemeId = 'ronin' | 'ukiyoe' | 'steampunk' | 'ramen' | 'phosphor' | 'arcade' | 'synthwave' | 'anime' | 'beige' | 'cyberpunk' | 'starship' | 'signal' | 'dark' | 'light' | 'vapor' | 'vapornight';
export type ThemeChoice = ThemeId | 'mixtape' | 'shuffle' | 'daynight';

export interface ThemeInfo {
  id: ThemeId;
  era: string;
  name: string;
  blurb: string;
  /** Ground, primary, then two data tones: the card's swatch strip. */
  swatches: string[];
}

/** In era order. Colors come from design/tokens.json; swatches only preview them. */
export const THEMES: ThemeInfo[] = [
  { id: 'ronin', era: '1645', name: 'Ronin', blurb: t('The Musashi era as an old notebook: sumi ink on tea-stained paper, a brushed ensō, a red seal.'), swatches: ['#efe4c8', '#1b1712', '#b0341f', '#3e5566'] },
  { id: 'ukiyoe', era: '1830', name: 'Ukiyo-e', blurb: t('A woodblock print: indigo waves and a red sun on washi paper.'), swatches: ['#f3ebd9', '#c8402e', '#2b5a8c', '#1f2a44'] },
  { id: 'steampunk', era: '1889', name: 'Steampunk', blurb: t('Brass, rivets and mahogany, with a gauge for your keys.'), swatches: ['#1d120a', '#d4a24c', '#4fae9b', '#d0703f'] },
  { id: 'ramen', era: '1958', name: 'Ramen shop', blurb: t('A late-night stall: red noren, a paper lantern, steam off the bowl.'), swatches: ['#1b1310', '#f2a03d', '#d93b30', '#7fc4b0'] },
  { id: 'phosphor', era: '1977', name: 'Phosphor', blurb: t('Amber terminal glow, scanlines and a boot sequence.'), swatches: ['#0d0a04', '#ffb000', '#62e08a', '#ffc870'] },
  { id: 'arcade', era: '1984', name: 'Arcade', blurb: t('Neon on black, pixel type, a high-score table for your fingers.'), swatches: ['#04040a', '#ffe14d', '#29f0ff', '#ff3df0'] },
  { id: 'synthwave', era: '1986', name: 'Synthwave', blurb: t('A sunset over an endless grid.'), swatches: ['#120f30', '#ff9e5e', '#4fe3f0', '#ff6ec7'] },
  { id: 'anime', era: '1995', name: 'Anime', blurb: t('Cel paint and bold outlines: speed lines, petals and today as an episode.'), swatches: ['#fffaf2', '#ff4f7b', '#29a8e0', '#2a1f3d'] },
  { id: 'beige', era: '1996', name: 'Beige Box', blurb: t('Bevels, navy title bars and a teal desktop.'), swatches: ['#d4cfc0', '#1c3d9e', '#00727a', '#a3204a'] },
  { id: 'cyberpunk', era: '2077', name: 'Cyberpunk', blurb: t('Neon in the rain: acid yellow, magenta and a flickering sign.'), swatches: ['#0d0b16', '#f5e64b', '#ff2a6d', '#00f0ff'] },
  { id: 'starship', era: '2350', name: 'Starship', blurb: t('A bridge console: rounded panels in orange and lavender, stars at warp.'), swatches: ['#000000', '#ff9c3d', '#9999ff', '#cc6699'] },
  { id: 'signal', era: '????', name: 'Signal', blurb: t('A transmission from somewhere else: glyphs, a beacon, bioluminescent green.'), swatches: ['#050c09', '#3dffb0', '#c86bff', '#3ad7ff'] },
  { id: 'dark', era: t('Now||the era of today'), name: 'Night shift', blurb: t('Calm, warm and dense. The default.'), swatches: ['#15130f', '#ffb347', '#4fd1c5', '#ff8fa3'] },
  { id: 'light', era: t('Now||the era of today'), name: 'Paper', blurb: t('The same, printed on warm paper.'), swatches: ['#f3ede0', '#c47400', '#1a9484', '#d8607b'] },
  { id: 'vapor', era: t('Now||the era of today'), name: 'Vapor', blurb: t('Frosted glass over soft pastel light, like a current OS.'), swatches: ['#fbfbff', '#7c5cff', '#ff6fa8', '#22b8cf'] },
  { id: 'vapornight', era: t('Now||the era of today'), name: 'Vapor night', blurb: t('The same glass after dark: deep indigo with neon pastel light.'), swatches: ['#141230', '#9d85ff', '#ff7eb6', '#4fd8eb'] },
];

/** Mixtape plays a different era each local day. */
const LAST_SHUFFLE = 'katsudo.shuffle-last';
let shuffled: ThemeId | null = null;

/** Shuffle: pick another era at random (not the one showing, nor the last one picked). */
export function reshuffle(): ThemeId {
  let last: string | null = null;
  try { last = localStorage.getItem(LAST_SHUFFLE); } catch { /* storage unavailable */ }
  const pool = THEMES.map((t) => t.id).filter((id) => id !== (shuffled ?? last));
  shuffled = pool[Math.floor(Math.random() * pool.length)];
  try { localStorage.setItem(LAST_SHUFFLE, shuffled); } catch { /* storage unavailable */ }
  return shuffled;
}

/** "Day and night": one era by day, another by night, and when each begins ("HH:MM"). */
export interface DayNight { day: string; night: string; dayAt: string; nightAt: string }
export const DAY_NIGHT: DayNight = { day: 'light', night: 'dark', dayAt: '07:00', nightAt: '19:00' };
let dayNight = DAY_NIGHT;
export function setDayNight(next: DayNight) {
  dayNight = next;
}
const minutes = (hhmm: string, fallback: number) => {
  const m = /^(\d{1,2}):(\d{2})$/.exec(hhmm);
  return m ? Number(m[1]) * 60 + Number(m[2]) : fallback;
};
/** Whether it is day by those two times. Night may begin before midnight or after it. */
export function isDay(cfg: DayNight, now = new Date()): boolean {
  const t = now.getHours() * 60 + now.getMinutes();
  const day = minutes(cfg.dayAt, 7 * 60);
  const night = minutes(cfg.nightAt, 19 * 60);
  return day <= night ? t >= day && t < night : t >= day || t < night;
}

export function resolveTheme(choice: string): ThemeId {
  if (choice === 'shuffle') return shuffled ?? reshuffle();
  if (choice === 'daynight') return resolveTheme(isDay(dayNight) ? dayNight.day : dayNight.night);
  if (choice === 'mixtape') {
    const d = new Date();
    const dayNumber = Math.floor((d.getTime() - d.getTimezoneOffset() * 60_000) / 86_400_000);
    return THEMES[dayNumber % THEMES.length].id;
  }
  return (THEMES.find((t) => t.id === choice)?.id ?? 'dark') as ThemeId;
}

export function applyTheme(choice: string) {
  document.documentElement.setAttribute('data-theme', resolveTheme(choice));
}

export function applyScale(percent: number) {
  // Chromium's zoom scales layout and text together, like the browser's own zoom.
  (document.documentElement.style as CSSStyleDeclaration & { zoom: string }).zoom = String(percent / 100);
}

export function applyMotion(on: boolean) {
  document.documentElement.classList.toggle('no-motion', !on);
}
