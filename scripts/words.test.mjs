// Every text in every language, and nothing in the language files that no longer belongs. Runs with
// `node --test scripts/problems.test.mjs`, which the suite's test program starts.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { FORMS, LANGS, places, root, table, used } from './words.mjs';
import * as words from '../src/words.ts';

const all = used();
const list = (bad) => assert.ok(!bad.length, `${bad.length}:\n${bad.slice(0, 30).join('\n')}`);
const speak = (lang) => words.useWords({ lang, table: lang === 'en' ? {} : table(lang), en: table('en') });

test('every text has every language', () => {
  assert.ok(all.size > 1000, `only ${all.size} texts found`);
  list(LANGS.flatMap((lang) => {
    const t = table(lang);
    return [...all].filter(([key]) => !(key in t)).map(([key, { files }]) => `${lang} misses ${JSON.stringify(key)} (${[...files]})`);
  }));
  const en = table('en');
  list([...all].filter(([key, { counted }]) => counted !== key in en).map(([key]) => `English forms: ${JSON.stringify(key)}`));
});

test('no language has a text that nobody uses', () => {
  list(['en', ...LANGS].flatMap((lang) => Object.keys(table(lang)).filter((key) => !all.has(key)).map((key) => `${lang}: ${JSON.stringify(key)}`)));
});

test('places and plural forms fit', () => {
  list(['en', ...LANGS].flatMap((lang) => Object.entries(table(lang)).flatMap(([key, text]) => {
    const forms = Array.isArray(text) ? text : [text];
    const bad = [];
    if (Array.isArray(text) !== !!all.get(key)?.counted || (Array.isArray(text) && text.length !== FORMS[lang])) bad.push('forms');
    if (forms.some((f) => typeof f !== 'string' || !f.trim() || f !== f.trim())) bad.push('empty or space around it');
    if (forms.some((f) => places(f) !== places(key))) bad.push('places');
    if (forms.some((f) => f.includes('||') || f.includes('¦'))) bad.push('a mark left in it');
    // A line of a list with commas between must keep them.
    if (/^\w+,\w+,\w+\|\|/.test(key) && forms.some((f) => f.split(',').length !== 3)) bad.push('columns');
    return bad.map((b) => `${lang}, ${b}: ${JSON.stringify(key)} → ${JSON.stringify(text)}`);
  })));
});

test('each number gets its own form', () => {
  const say = (lang, n) => (speak(lang), words.tn('{n} days', n));
  assert.deepEqual([1, 2, 0].map((n) => say('en', n)), ['1 day', '2 days', '0 days']);
  assert.deepEqual([1, 2].map((n) => say('de', n)), ['1 Tag', '2 Tage']);
  assert.deepEqual([1, 2, 5, 11, 12, 21, 22, 111, 122].map((n) => say('ru', n)),
    ['1 день', '2 дня', '5 дней', '11 дней', '12 дней', '21 день', '22 дня', '111 дней', '122 дня']);
  assert.equal(say('ja', 1), '1 日');
  speak('en');
});

test('numbers, percentages and lengths of time are the language’s own', () => {
  const said = (lang) => (speak(lang), [words.num(12345.6, 1), words.percent(0.42), words.duration(3900), words.weekdays()[0]].map((s) => s.replace(/\s/g, ' ')));
  assert.deepEqual(said('en'), ['12,345.6', '42%', '1h 05m', 'Mon']);
  assert.deepEqual(said('de').slice(0, 2), ['12.345,6', '42 %']);
  assert.equal(said('de')[3], 'Mo');
  assert.deepEqual(said('ru').slice(0, 2), ['12 345,6', '42 %']);
  assert.equal(said('ja')[3], '月');
  assert.equal(said('ko')[3], '월');
  speak('en');
});

test('what is put in is never read as a place, and a missing text stays English', () => {
  speak('de');
  assert.equal(words.t('{a} of {b}||nowhere', { a: '{b}', b: 2 }), '{b} of 2');
  words.useWords({ lang: 'de', table: {}, en: table('en') });
  assert.equal(words.t('Settings'), 'Settings');
  assert.equal(words.tn('{n} days', 1), '1 day');
  speak('en');
});

test('Settings offers the languages the program speaks, by the same names', () => {
  const rust = readFileSync(`${root}src-tauri/src/words.rs`, 'utf8');
  for (const [tag, name] of words.LANGUAGES) {
    assert.match(rust, new RegExp(`=> "${tag}",`));
    assert.match(rust, new RegExp(`=> "${name}",`));
  }
  assert.deepEqual(words.LANGUAGES.map(([tag]) => tag), ['en', ...LANGS]);
});

test('the receipt’s lines fit its paper', () => {
  // 34 columns, a Chinese, Japanese or Korean letter takes two; right of each stands a number.
  const wide = (s) => [...s].reduce((n, c) => n + (/[\u1100-\u11ff\u2e80-\u9fff\uac00-\ud7af\uff00-\uff60]/.test(c) ? 2 : 1), 0);
  const room = { 'ITEM': 20, 'BY DEPARTMENT': 32, 'SUBTOTAL (ACTIVE)': 25, 'LONGEST STRETCH': 25, 'POINTER TRAVEL': 24, 'TOTAL': 20 };
  const bad = [];
  for (const [text, max] of Object.entries(room)) {
    const key = [...all.keys()].find((k) => k.split('||')[0] === text);
    assert.ok(key, `the receipt has no ${text}`);
    for (const lang of LANGS) if (wide(table(lang)[key]) > max) bad.push(`${lang}: ${table(lang)[key]}`);
  }
  list(bad);
});
