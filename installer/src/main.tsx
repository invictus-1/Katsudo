import { invoke } from '@tauri-apps/api/core';
import '@fontsource-variable/bricolage-grotesque';
import '@fontsource/ibm-plex-sans/400.css';
import '@fontsource/ibm-plex-sans/600.css';
import '@fontsource/ibm-plex-mono/400.css';
import '@fontsource/ibm-plex-mono/500.css';
import '@fontsource/vt323/400.css';
import '@fontsource/press-start-2p/400.css';
import '@fontsource/orbitron/700.css';
import '../../src/ds/tokens.css';
import '../../src/ds/katsudo.css';
import '../../src/themes/themes.css';
import './setup.css';
import { useWordFonts } from '../../src/wordfonts';
import { lang, loadWords, type Words } from '../../src/words';

// The words first: the pages hold texts from the start.
loadWords(() => invoke<Words>('words')).then(() => {
  useWordFonts(lang);
  return import('./start');
});
