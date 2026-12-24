import { useEffect, useState } from 'react';
import { api, type Update } from '../api';
import { Button, Icon, Panel, Switch } from '../ds/katsudo';
import { bytesText, todayIso } from '../lib';
import { t } from '../words';

const releaseUrl = (version: string) => `https://github.com/invictus-1/Katsudo/releases/tag/v${version}`;

const LATER = 'katsudo.update.later';
const LATER_EVENT = 'katsudo-update-later';
let laterDay = '';

/** Say no more about the update today: "Later", or a check made by hand in Settings. */
function later() {
  laterDay = todayIso();
  try { localStorage.setItem(LATER, laterDay); } catch { /* remembered for this run only */ }
  window.dispatchEvent(new Event(LATER_EVENT));
}
function isLater() {
  const today = todayIso();
  if (laterDay === today) return true;
  try { return localStorage.getItem(LATER) === today; } catch { return false; }
}

/** Updates: a check once a day (unless turned off) or when you ask, and signed installers.
 *  `found` is a newer version a check has already seen. */
export function UpdatesPanel({ version, found, auto }: { version: string; found: string | null; auto: boolean }) {
  const [state, setState] = useState<'idle' | 'checking' | 'installing' | 'started'>('idle');
  const [update, setUpdate] = useState<Update | null>(null);
  const [daily, setDaily] = useState(auto);
  const [error, setError] = useState('');
  // What this panel just asked beats what an earlier check found.
  const latest = update ? (update.newer ? update.latest : null) : found;
  const check = async () => {
    setState('checking');
    setError('');
    try {
      const u = await api.checkUpdate();
      setUpdate(u);
      if (u.newer) later(); // it is said here: the notice need not say it again today
    } catch (e) {
      setError(String(e));
    } finally {
      setState('idle');
    }
  };
  const install = async () => {
    setState('installing');
    setError('');
    try {
      await api.installUpdate();
      setState('started');
    } catch (e) {
      setError(String(e));
      setState('idle');
    }
  };
  return (
    <Panel title={t('Updates')}>
      <div className="settings-list">
        <div className="setting-row">
          <div>
            <div className="text-body">Katsudō {version}</div>
            <div className="text-small faint" role="status">
              {state === 'checking' ? t('Asking GitHub…')
                : state === 'installing' ? t('Downloading and checking the signature…')
                : state === 'started' ? t('The installer is open. It closes Katsudō, upgrades it and keeps all your data.')
                : latest ? update?.size ? t('Katsudō {version} is out ({size}).', { version: latest, size: bytesText(update.size) }) : t('Katsudō {version} is out.', { version: latest })
                : update ? t('You have the newest version.')
                : daily ? t('Katsudō asks GitHub once a day.')
                : t('Katsudō never checks unless you ask.')}
            </div>
          </div>
          <div className="row">
            {latest && state !== 'started' && (
              <Button variant="primary" onClick={install} disabled={state !== 'idle'}>{t('Download and install')}</Button>
            )}
            {latest && <Button variant="ghost" onClick={() => api.openLink(update?.url ?? releaseUrl(latest))}>{t('What\'s new')}</Button>}
            {!latest && <Button onClick={check} disabled={state !== 'idle'}>{t('Check for updates')}</Button>}
          </div>
        </div>
        <Switch defaultChecked={auto} label={t('Check once a day')}
          hint={t('Asks GitHub which version is newest, once a day, and tells you when you open Katsudō. Only the question is sent: nothing about you or your data, and nothing installs unless you say so. Off: Katsudō never checks unless you ask.')}
          onChange={(v) => {
            setDaily(v);
            api.setSetting('update_auto', String(v));
          }} />
        <p className="text-small faint">
          {t('Installers are signed: Katsudō checks each download against its own key and refuses anything that doesn\'t match.')}
        </p>
        {error && <p className="error" role="alert">{error}</p>}
      </div>
    </Panel>
  );
}

/** A newer version is out: said above the status bar whenever Katsudō is opened, until it is
 *  installed or put off with "Later", which holds until tomorrow. */
export function UpdateNotice({ version, latest }: { version: string; latest: string | null }) {
  const [, redraw] = useState(0);
  const [state, setState] = useState<'idle' | 'installing' | 'started'>('idle');
  const [error, setError] = useState('');
  useEffect(() => {
    const on = () => redraw((n) => n + 1);
    window.addEventListener(LATER_EVENT, on);
    return () => window.removeEventListener(LATER_EVENT, on);
  }, []);
  if (!latest || (state === 'idle' && isLater())) return null;
  const install = async () => {
    setState('installing');
    setError('');
    try {
      await api.installUpdate();
      setState('started');
    } catch (e) {
      setError(String(e));
      setState('idle');
    }
  };
  return (
    <div className="update-note" role="status">
      <div className="update-note-head">
        <Icon name="import" />
        <span className="text-strong">{t('Katsudō {version} is out', { version: latest })}</span>
      </div>
      <p className={error ? 'text-small error' : 'text-small muted'}>
        {error ? error
          : state === 'installing' ? t('Downloading and checking the signature…')
          : state === 'started' ? t('The installer is open. It closes Katsudō, upgrades it and keeps all your data.')
          : t('You have {version}. Installing keeps all your data.', { version })}
      </p>
      {state !== 'started' && (
        <div className="row">
          <Button size="sm" variant="primary" onClick={install} disabled={state !== 'idle'}>{t('Install')}</Button>
          <Button size="sm" variant="ghost" onClick={() => { api.openLink(releaseUrl(latest)).catch((e) => setError(String(e))); }}>{t('What\'s new')}</Button>
          <Button size="sm" variant="ghost" disabled={state !== 'idle'} onClick={() => { setError(''); later(); }}>{t('Later')}</Button>
        </div>
      )}
    </div>
  );
}
