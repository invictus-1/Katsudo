import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, Icon, Panel, Switch } from '../ds/katsudo';
import { problems, type ProblemLog } from '../problems';
import { date, t, tn } from '../words';

/** Settings opens at the list instead of at its top. */
let wanted = false;
export const openAtProblems = () => { wanted = true; window.dispatchEvent(new Event('katsudo-problems')); };

/** "2026-12-12 16:40" as "12 Dec 16:40". */
function told(when: string): string {
  const [y, m, d, h, min] = when.split(/\D/).map(Number);
  return `${date(new Date(y, m - 1, d), { day: 'numeric', month: 'short' })} ${String(h).padStart(2, '0')}:${String(min).padStart(2, '0')}`;
}

/** What went wrong lately, and the whole report before it's copied. */
export function ProblemsPanel() {
  const [log, setLog] = useState<ProblemLog | null>(null);
  const [said, setSaid] = useState('');
  /** The file couldn't be emptied or switched off, so it would be wrong to act as if it was. */
  const [stuck, setStuck] = useState(false);
  const here = useRef<HTMLDivElement>(null);
  const read = useCallback(() => problems.read().then(setLog, () => {}), []);
  useEffect(() => { void read(); }, [read]);
  const loaded = log !== null;
  useEffect(() => {
    const go = () => {
      if (!wanted || !here.current) return;
      wanted = false;
      here.current.scrollIntoView({ block: 'start' });
      here.current.focus({ preventScroll: true });
    };
    if (loaded) go();
    // Already on this page: what came since is read too.
    const again = () => { go(); void read(); };
    window.addEventListener('katsudo-problems', again);
    return () => window.removeEventListener('katsudo-problems', again);
  }, [loaded, read]);
  if (!log) return null;

  const copy = () => {
    // What is on the screen, not what may have been added since.
    navigator.clipboard.writeText(log.report).then(() => setSaid(t('Copied.')), () => setSaid(t('Couldn\'t copy it. Select the text above instead.')));
  };
  const change = async (done: Promise<boolean>, after = '') => {
    const worked = await done.catch(() => false);
    setStuck(!worked);
    setSaid(worked ? after : '');
    await read();
  };
  const clear = async () => {
    await change(problems.clear(), t('Deleted.'));
    // The button is gone with the list, so the focus goes to the panel.
    here.current?.focus({ preventScroll: true });
  };
  return (
    <div ref={here} tabIndex={-1} className="problems-panel">
      <Panel title={t('Problems')}>
        <div className="settings-list">
          <p className="text-small faint">
            {t('When something goes wrong, Katsudō writes down what, in which part of it, and when, so it\'s easier to fix. It never writes down names of apps, websites, people, PCs, files or folders, window titles, or anything you type. The list stays on this PC, and Katsudō removes entries older than 30 days.')}
          </p>
          {!log.kept ? (
            <p className="text-body">{t('This copy of Katsudō keeps no list, because it runs as administrator or another copy is using its folder.')}</p>
          ) : (
            <>
              {log.list.length ? (
                <>
                  <ul className="problems">
                    {log.list.map((p, i) => (
                      <li key={i} className="problem">
                        <div className="problem-head">
                          <span className="text-strong">{t(p.place)}</span>
                          <span className="data-sm faint">{told(p.when)}{p.times > 1 ? ` · ${tn('{n} times', p.times)}` : ''}</span>
                        </div>
                        <p className="text-body">{t(p.what)}</p>
                        <p className="text-small muted">{t(p.fix)}</p>
                        <span className="data-sm faint problem-code">{t('code {n}', { n: p.code })}{p.detail ? ` · ${p.detail}` : ''} · {p.spot} · Katsudō {p.version}</span>
                      </li>
                    ))}
                  </ul>
                  <div>
                    <div className="text-body">{t('Report')}</div>
                    <div className="text-small faint">{t('This is all that gets copied. Katsudō never sends it: paste it wherever you ask for help.')}</div>
                  </div>
                  <pre className="problem-report" tabIndex={0} aria-label={t('The report')}>{log.report}</pre>
                  <div className="row">
                    <Button icon="export" onClick={copy}>{t('Copy report')}</Button>
                    <Button variant="ghost" onClick={clear}>{t('Delete all')}</Button>
                  </div>
                </>
              ) : (
                <p className="text-body muted">{log.on ? t('The list is empty.') : t('Recording is off.')}</p>
              )}
              <p className="text-small muted problems-said" role="status">{said}</p>
              <Switch checked={log.on} label={t('Keep a list of problems')} hint={t('Turning it off also deletes the list.')}
                onChange={(v) => { void change(problems.record(v)); }} />
              {stuck && (
                <p className="error" role="alert">
                  {t('That didn\'t work, so nothing has changed. Another program may be using the file with the list. Wait a moment and try again.')}
                </p>
              )}
            </>
          )}
        </div>
      </Panel>
    </div>
  );
}

/** Said once after Katsudō ended without closing. */
export function CrashNotice({ onShow }: { onShow: () => void }) {
  const [crashed, setCrashed] = useState(false);
  useEffect(() => { problems.endedBadly().then((yes) => { if (yes) setCrashed(true); }, () => {}); }, []);
  if (!crashed) return null;
  return (
    <div className="update-note" role="status">
      <div className="update-note-head">
        <Icon name="alert" />
        <span className="text-strong">{t('Katsudō didn\'t close properly last time')}</span>
      </div>
      <p className="text-small muted">{t('What Katsudō knows about it is in Settings, under Problems.')}</p>
      <div className="row">
        <Button size="sm" onClick={() => { setCrashed(false); onShow(); }}>{t('Show me')}</Button>
        <Button size="sm" variant="ghost" onClick={() => setCrashed(false)}>{t('Dismiss')}</Button>
      </div>
    </div>
  );
}
