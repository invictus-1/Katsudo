// node --test scripts/names.test.mjs      (after npm run ds)
// What a screen reader says of a button is all of its words one after the other: they need spaces, though the page needs none.
// A plain space beside a flex box's parts never gets to a screen reader (heard: "Timeline2"), so it is in a part of its own that takes no room.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createElement as h } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const words = (e) => renderToStaticMarkup(e).replace(/<[^>]*>/g, '').trim();

test('a page in the side bar is said apart from its key and its number', async () => {
  const { NavItem } = await import('../src/ds/katsudo.js');
  assert.equal(words(h(NavItem, { label: 'Timeline', kbd: '2' })), 'Timeline 2');
  assert.match(renderToStaticMarkup(h(NavItem, { label: 'Timeline', kbd: '2' })), /Timeline<\/span><i class="apart"> <\/i>/);
  assert.match(readFileSync(new URL('../src/app.css', import.meta.url), 'utf8'), /\.apart \{ position: absolute; white-space: pre !important; \}/);
  assert.equal(words(h(NavItem, { label: 'Roadmap' })), 'Roadmap');
});
test('another page is said once, and by every way to it', () => {
  const app = readFileSync(new URL('../src/App.tsx', import.meta.url), 'utf8'), css = readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  assert.match(app, /<p className="page-said" role="status">\{\[\.\.\.NAV, \.\.\.NAV_DATA\]\.find\(\(n\) => n\.id === view\)\?\.label\}<\/p>/);
  // Every page has a name there, and what is said isn't seen but isn't hidden from a screen reader either.
  const pages = [...app.matchAll(/\{view === '(\w+)'/g)].map((m) => m[1]), named = [...app.slice(app.indexOf('NAV'), app.indexOf('function Shell')).matchAll(/\bid: '(\w+)'/g)].map((m) => m[1]);
  assert.ok(pages.length > 10);
  assert.deepEqual(pages.filter((p) => !named.includes(p)), []);
  const rule = css.match(/\.page-said \{([^}]*)\}/)[1];
  assert.match(rule, /position: absolute/);
  assert.doesNotMatch(rule, /display: none|visibility/);
});
test('Search and the eras are said word by word', () => {
  const read = (f) => readFileSync(new URL(`../src/${f}`, import.meta.url), 'utf8');
  assert.match(read('App.tsx'), /t\('Search'\)\}<\/span><i className="apart"> <\/i>\s*<kbd/);
  const eras = read('views/Settings.tsx').match(/theme-era">.*$/gm);
  assert.equal(eras.length, 4);
  for (const e of eras) assert.match(e, /<\/span><\/div><i className="apart"> <\/i>/);
});
