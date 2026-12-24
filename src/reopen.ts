// After choosing another language the page is loaded again: every text comes with it. It opens at Settings again.
const KEY = 'katsudo.reopen';

export function reopen() {
  try { sessionStorage.setItem(KEY, 'settings'); } catch { /* storage unavailable: it opens at Today */ }
  location.reload();
}

/** The page to open at after that, once. */
export function reopened(): string | null {
  try {
    const page = sessionStorage.getItem(KEY);
    sessionStorage.removeItem(KEY);
    return page;
  } catch {
    return null;
  }
}
