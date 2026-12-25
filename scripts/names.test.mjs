// node --test scripts/names.test.mjs      (after npm run ds)
// What a screen reader says of a button is all of its words one after the other: they need spaces, though the page needs none.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createElement as h } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const words = (e) => renderToStaticMarkup(e).replace(/<[^>]*>/g, '').trim();

test('a page in the side bar is said apart from its key and its number', async () => {
  const { NavItem } = await import('../src/ds/katsudo.js');
  assert.equal(words(h(NavItem, { label: 'Timeline', kbd: '2' })), 'Timeline 2');
  assert.equal(words(h(NavItem, { label: 'Roadmap' })), 'Roadmap');
});
test('Search and the eras are said word by word', () => {
  const read = (f) => readFileSync(new URL(`../src/${f}`, import.meta.url), 'utf8');
  assert.match(read('App.tsx'), /t\('Search'\)\}<\/span>\{' '\}\s*<kbd/);
  const eras = read('views/Settings.tsx').match(/theme-era">.*$/gm);
  assert.equal(eras.length, 4);
  for (const e of eras) assert.match(e, /<\/span><\/div>\{' '\}/);
});
