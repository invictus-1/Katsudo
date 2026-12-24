// Every text Katsudō shows, found where it's used: in the pages, the setup, the design system and both programs.
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

export const root = fileURLToPath(new URL('../', import.meta.url));
export const LANGS = ['de', 'es', 'ru', 'zh', 'ja', 'ko'];
/** How many forms a counted text has. */
export const FORMS = { en: 2, de: 2, es: 2, ru: 3, zh: 1, ja: 1, ko: 1 };

function files(dir, ends, out = []) {
  for (const name of readdirSync(root + dir)) {
    const path = `${dir}/${name}`;
    if (name === 'target' || name === 'node_modules' || name === 'ds' || name === 'dist') continue;
    if (statSync(root + path).isDirectory()) files(path, ends, out);
    else if (ends.some((e) => name.endsWith(e))) out.push(path);
  }
  return out;
}

const uncomment = (code) => code.replace(/^[ \t]*(\/\/|\*|\/\*\*).*$/gm, '');

/** key -> { counted, files } */
export function used() {
  const found = new Map();
  const add = (key, file, counted) => {
    const had = found.get(key) ?? { counted: false, files: new Set() };
    had.counted ||= counted;
    had.files.add(file);
    found.set(key, had);
  };
  const pages = [...files('src', ['.ts', '.tsx']), ...files('installer/src', ['.ts', '.tsx']), 'design/bundle.js'];
  for (const file of pages) {
    const code = uncomment(readFileSync(root + file, 'utf8'));
    for (const [, call, quoted] of code.matchAll(/(?<![\w.$])(t|tn|tx|txn|key|counted)\(\s*('(?:[^'\\\n]|\\.)*')/g)) {
      // eslint-disable-next-line no-new-func -- a string literal of our own source
      add(Function(`return ${quoted}`)(), file, call === 'tn' || call === 'txn' || call === 'counted');
    }
  }
  const programs = [...files('src-tauri/src', ['.rs']), ...files('installer/src-tauri/src', ['.rs'])].filter((f) => !f.endsWith('/words.rs'));
  for (const file of programs) {
    const code = uncomment(readFileSync(root + file, 'utf8'));
    for (const [, , quoted] of code.matchAll(/(?<![\w.$])(tr|fill|key)\(\s*("(?:[^"\\\n]|\\.)*")/g)) add(JSON.parse(quoted.replace(/\\'/g, "'")), file, false);
    // Three texts for each problem: where, what happened, what to try.
    if (file.endsWith('/problem_list.rs')) {
      for (const [, texts] of code.matchAll(/^\s+\w+ = \d+, (.*);\s*$/gm)) {
        for (const text of JSON.parse(`[${texts}]`)) if (text) add(text, file, false);
      }
    }
  }
  return found;
}

export const table = (lang) => JSON.parse(readFileSync(`${root}lang/${lang}.json`, 'utf8'));
export const places = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join(' ');
