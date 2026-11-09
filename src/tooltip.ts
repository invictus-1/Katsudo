// Instant tooltips, in the era's own look, for anything with a data-hint attribute. One
// element follows the pointer above the page, so a tip is never clipped by the box it's in
// (the browser's own title tooltips wait a second and ignore the era). Install once.
let tip: HTMLDivElement | null = null;
let current: Element | null = null;
let watch = 0;

function place(x: number, y: number) {
  if (!tip) return;
  // The pointer is in window pixels; the tip lives inside the page, which Settings may have
  // zoomed. Work in the page's own pixels.
  const zoom = Number((document.documentElement.style as CSSStyleDeclaration & { zoom: string }).zoom) || 1;
  const [w, h] = [tip.offsetWidth, tip.offsetHeight];
  const [px, py, vw] = [x / zoom, y / zoom, window.innerWidth / zoom];
  const left = Math.min(Math.max(8, px - w / 2), vw - w - 8);
  // Above the pointer, or below it when there's no room.
  const top = py - h - 14 < 8 ? py + 20 : py - h - 14;
  tip.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
}

function hide() {
  current = null;
  if (tip) tip.hidden = true;
  window.clearInterval(watch);
  watch = 0;
}

export function installTooltips() {
  if (tip) return;
  tip = document.createElement('div');
  tip.className = 'hint-tip';
  tip.setAttribute('aria-hidden', 'true');
  tip.hidden = true;
  document.body.appendChild(tip);
  document.addEventListener('pointermove', (e) => {
    const el = (e.target as Element | null)?.closest?.('[data-hint]') ?? null;
    if (!el) return hide();
    if (el !== current) {
      current = el;
      tip!.textContent = el.getAttribute('data-hint');
      tip!.hidden = false;
      // What it describes can go away under a still pointer (a page change, a refresh).
      if (!watch) watch = window.setInterval(() => { if (current && !current.isConnected) hide(); }, 300);
    }
    place(e.clientX, e.clientY);
  }, { passive: true });
  document.addEventListener('pointerleave', hide);
  window.addEventListener('blur', hide);
  document.addEventListener('scroll', hide, { capture: true, passive: true });
}
