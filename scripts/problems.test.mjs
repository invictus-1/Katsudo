// node --test scripts/problems.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { placeOf } from '../src/problems.ts';
import './words.test.mjs';

test('a page error gives its place and nothing else', () => {
  globalThis.location = { origin: 'http://tauri.localhost' };
  const error = (message, stack) => Object.assign(new Error(message), { stack });
  const own = '    at load (http://tauri.localhost/assets/index-abc.js:1:48211)';
  assert.deepEqual(placeOf(error('x is null', `TypeError: x is null\n${own}`)), [1, 48211]);
  assert.deepEqual(placeOf(error('x is null', `TypeError: x is null\n    at http://elsewhere.example/a.js:7:8\n${own}`)), [1, 48211]);
  // A text made to look like a place.
  const fake = `no such app\n    at f (http://tauri.localhost/diary.js:1987:512)`;
  assert.deepEqual(placeOf(error(fake, `Error: ${fake}\n${own}`)), [1, 48211]);
  assert.deepEqual(placeOf(error('', `Error\n${own}`)), [0, 0]);
  assert.deepEqual(placeOf(error('other', `Error: changed\n${own}`)), [0, 0]);
  assert.deepEqual(placeOf('My diary - Notepad'), [0, 0]);
});
