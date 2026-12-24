// The eras' own faces have Latin letters only. In another language the letters they miss come from faces Windows
// has, under the same names: so every rule of every era goes on as it is written. The drawn Japanese titles have
// faces of their own ("Katsudo …") and stay the same in every language.

/** The faces and the weights they have. `ru`: what stands in for their Cyrillic, if they have none. `size`: how
 *  much larger the others are drawn, for faces set so small that only their own letters can be read. */
const FACES: { name: string; weights: string[]; ru?: string[]; size?: number }[] = [
  { name: 'IBM Plex Sans', weights: ['400', '500', '600'] },
  { name: 'IBM Plex Mono', weights: ['400', '500'] },
  { name: 'Bricolage Grotesque Variable', weights: ['200 800'], ru: ['Segoe UI Semibold', 'Segoe UI'] },
  { name: 'VT323', weights: ['400'], ru: ['Consolas'], size: 90 },
  { name: 'Press Start 2P', weights: ['400'], size: 130 },
  { name: 'Orbitron', weights: ['700'], ru: ['Segoe UI Bold'] },
  { name: 'Shippori Mincho', weights: ['800'], ru: ['Georgia Bold'] },
  { name: 'Cinzel', weights: ['700'], ru: ['Georgia Bold'] },
  { name: 'Special Elite', weights: ['400'], ru: ['Courier New Bold', 'Courier New'] },
  { name: 'Dela Gothic One', weights: ['400'], ru: ['Segoe UI Black', 'Arial Black'] },
  { name: 'Bangers', weights: ['400'], ru: ['Impact'] },
  { name: 'Rajdhani', weights: ['700'], ru: ['Segoe UI Bold'] },
  { name: 'Share Tech Mono', weights: ['400'], ru: ['Consolas'] },
  { name: 'Antonio', weights: ['700'], ru: ['Arial Narrow Bold', 'Arial Bold'] },
  { name: 'Major Mono Display', weights: ['400'], ru: ['Consolas'] },
  { name: 'Yuji Boku', weights: ['400'], ru: ['Georgia'] },
];
/** Thin and bold, by every name Windows knows them under. */
const EAST: Record<string, [string[], string[]]> = {
  zh: [['Microsoft YaHei UI', 'Microsoft YaHei'], ['Microsoft YaHei UI Bold', 'Microsoft YaHei Bold']],
  ja: [['Yu Gothic UI Regular', 'Yu Gothic UI', 'Meiryo UI'], ['Yu Gothic UI Bold', 'Meiryo UI Bold']],
  ko: [['Malgun Gothic'], ['Malgun Gothic Bold']],
};
const RANGE = {
  ru: 'U+0400-052F',
  east: 'U+1100-11FF, U+2018-201D, U+2026, U+2E80-9FFF, U+AC00-D7AF, U+F900-FAFF, U+FF00-FFEF',
};

export function wordFonts(lang: string): string {
  const face = (name: string, weight: string, from: string[], range: string, size = 100) =>
    `@font-face { font-family: "${name}"; font-weight: ${weight}; src: ${from.map((f) => `local("${f}")`).join(', ')}; unicode-range: ${range};${size === 100 ? '' : ` size-adjust: ${size}%;`} }`;
  if (lang === 'ru') return FACES.flatMap((f) => (f.ru ? f.weights.map((w) => face(f.name, w, f.ru!, RANGE.ru)) : [])).join('\n');
  const east = EAST[lang];
  if (!east) return '';
  return FACES.flatMap((f) => f.weights.map((w) => face(f.name, w, east[parseInt(w) >= 600 || w.includes(' ') ? 1 : 0], RANGE.east, f.size))).join('\n');
}

export function useWordFonts(lang: string) {
  const css = wordFonts(lang);
  if (css) document.head.append(Object.assign(document.createElement('style'), { textContent: css }));
}
