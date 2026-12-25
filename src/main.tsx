import { invoke } from '@tauri-apps/api/core';
import '@fontsource-variable/bricolage-grotesque';
import '@fontsource/ibm-plex-sans/400.css';
import '@fontsource/ibm-plex-sans/500.css';
import '@fontsource/ibm-plex-sans/600.css';
import '@fontsource/ibm-plex-mono/400.css';
import '@fontsource/ibm-plex-mono/500.css';
// Era faces. Bundled locally; a face's file only loads when its era is on screen.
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
import './fonts/kanji/kanji.css';
import './ds/tokens.css';
import './ds/katsudo.css';
import './app.css';
import './themes/themes.css';
import './themes/detail.css';
import { watchPage } from './problems';
import { useWordFonts } from './wordfonts';
import { lang, loadWords, type Words } from './words';
import { installTooltips } from './tooltip';

watchPage();
installTooltips();

// Windows' web menu and the browser's own shortcuts (reload, print, find) have no place in the app.
if (!import.meta.env.DEV) {
  window.addEventListener('contextmenu', (e) => {
    if (!(e.target as Element | null)?.closest?.('input, textarea')) e.preventDefault();
  });
  window.addEventListener('keydown', (e) => {
    if (['F3', 'F5', 'F7'].includes(e.key) || (e.ctrlKey && !e.altKey && ['r', 'p', 'f', 'g', 'j', 's', 'u'].includes(e.key.toLowerCase()))) e.preventDefault();
  });
}

// The words first: what the pages are made of holds texts from the start.
loadWords(() => invoke<Words>('words')).then(() => {
  useWordFonts(lang);
  return import('./start');
});
