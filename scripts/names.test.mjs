// node --test scripts/names.test.mjs      (after npm run ds)
// A button with more than one text in it is read as one word by a real screen reader ("Timeline2", heard with NVDA), whatever gap or
// space is between them: so it has a name of its own, with all of its words.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createElement as h } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const label = (e) => renderToStaticMarkup(e).match(/^<button[^>]* aria-label="([^"]*)"/)?.[1];

test('a page in the side bar is said apart from its key and its number', async () => {
  const { NavItem } = await import('../src/ds/katsudo.js');
  assert.equal(label(h(NavItem, { label: 'Timeline', kbd: '2' })), 'Timeline, 2');
  assert.equal(label(h(NavItem, { label: 'Tags', count: 0, kbd: '7' })), 'Tags, 0, 7');
  assert.equal(label(h(NavItem, { label: 'Roadmap' })), 'Roadmap');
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
  assert.match(read('App.tsx'), /className="nav-search" aria-label=\{`\$\{t\('Search'\)\}, \$\{t\('Ctrl'\)\} K`\}/);
  const settings = read('views/Settings.tsx');
  assert.equal(settings.match(/className=\{`theme-card/g).length, 1); // every era is made in one place
  assert.match(settings, /aria-label=\{\[name, era, blurb\]\.join\(', '\)\}/);
});
