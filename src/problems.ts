// The problem log (src-tauri/src/problems.rs), from the window's side. An error in the page is noted as a line and a
// column of Katsudō's own code, never with its text, which can hold an app's name or a window's title.
import { invoke } from '@tauri-apps/api/core';

/** Something that went wrong. `when` is "2026-12-12 16:40", local time; `spot` a source file and line. */
export interface Problem { when: string; version: string; place: string; what: string; fix: string; code: number; detail: string; spot: string; times: number }
/** `kept` is false where this copy keeps no list: it runs as administrator, or another copy has the folder. */
export interface ProblemLog { on: boolean; kept: boolean; list: Problem[]; report: string }

export const problems = {
  read: () => invoke<ProblemLog>('problem_log'),
  /** False: the file couldn't be emptied. */
  clear: () => invoke<boolean>('clear_problems'),
  record: (on: boolean) => invoke<boolean>('record_problems', { on }),
  endedBadly: () => invoke<boolean>('ended_badly'),
};

/** A page couldn't get what it shows. */
export const noteRead = () => { invoke('read_problem').catch(() => {}); };

/** Plenty to see what's wrong. An error on every frame mustn't keep Katsudō busy. */
let left = 40;
function notePage(error: unknown): void {
  if (!(error instanceof Error) || left-- <= 0) return;
  const [line, column] = placeOf(error);
  invoke('page_problem', { line, column }).catch(() => {});
}

/** The line and column where an error started, from its stack. The text in front is cut off first, and only places in
 *  Katsudō's own files count. */
export function placeOf(error: unknown): [number, number] {
  if (!(error instanceof Error) || typeof error.stack !== 'string' || !error.message) return [0, 0];
  const at = error.stack.indexOf(error.message);
  if (at < 0) return [0, 0]; // can't tell the text from the places
  const n = (x: string) => (Number(x) < 1e9 ? Number(x) : 0);
  for (const call of error.stack.slice(at + error.message.length).split('\n').slice(1)) {
    const m = /^\s+at (?:.* \()?(https?:\/\/[^\s()]+?):(\d+):(\d+)\)?$/.exec(call);
    if (m && m[1].startsWith(`${location.origin}/`)) return [n(m[2]), n(m[3])];
  }
  return [0, 0];
}

export function watchPage(): void {
  // Files that don't load, and the browser's remarks about measuring late, come without an error.
  addEventListener('error', (e) => notePage(e.error));
  // Anything else thrown is an answer from Katsudō's other half, which notes what is worth it.
  addEventListener('unhandledrejection', (e) => notePage(e.reason));
}
