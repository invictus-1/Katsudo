import { useState } from 'react';
import { open, save } from '@tauri-apps/plugin-dialog';
import { api } from '../api';
import { Button, Panel } from '../ds/katsudo';
import { dateTime, shortDay, useData } from '../lib';
import { listGap, t } from '../words';

/** Your other PCs: export this one, keep a sync folder, and see what came from where. */
export function OtherPcs({ onImported }: { onImported: () => void }) {
  const pcs = useData(api.pcs, []);
  const [busy, setBusy] = useState('');
  const [message, setMessage] = useState('');
  const p = pcs.data;
  const act = async (what: string, run: () => Promise<string | void>) => {
    setBusy(what);
    setMessage('');
    try {
      const m = await run();
      if (m) setMessage(m);
      pcs.reload();
      onImported();
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy('');
    }
  };
  if (!p) return null;
  const range = (f: string | null, l: string | null) => (f && l ? `${shortDay(f)} – ${shortDay(l)}` : t('no days yet'));

  const exportThis = () => act('export', async () => {
    const path = await save({ defaultPath: `katsudo-${p.this.name}.db`, filters: [{ name: t('Katsudō database'), extensions: ['db'] }] });
    if (!path) return;
    await api.exportPc(path);
    return t('Saved. On your other PC, choose this file under "Another PC" above.');
  });
  const chooseFolder = () => act('folder', async () => {
    const dir = await open({ directory: true, multiple: false, title: t('Choose a folder all your PCs can reach') });
    if (typeof dir !== 'string') return;
    await api.setSetting('sync_dir', dir, true);
    const got = await api.syncNow();
    return got.length ? t('Synced. Brought in {names}.', { names: got.join(listGap) }) : t('Synced. This PC\'s file is in the folder; no other PC\'s file there yet.');
  });
  const syncNow = () => act('sync', async () => {
    const got = await api.syncNow();
    return got.length ? t('Brought in {names}.', { names: got.join(listGap) }) : t('Up to date.');
  });
  const stop = () => act('stop', async () => { await api.setSetting('sync_dir', '', true); return t('Stopped syncing. Nothing was deleted.'); });
  const remove = (device: string, name: string) => act(device, async () => {
    if (!window.confirm(t('Remove {name}\'s history from this PC? A backup is made first; {name} itself is untouched.', { name }))) return;
    await api.removePc(device);
    return t('Removed {name}.', { name });
  });

  return (
    <Panel title={t('Your PCs')}>
      <div className="pcs">
        <p className="text-small faint">{t('Exports and sync files contain the whole database, including settings, recorded titles and imported history. Anyone with the file can read it.')}</p>
        <div className="pcs-row">
          <div>
            <div className="text-strong">{t('This PC')} · {p.this.name}</div>
            <div className="text-small faint">{range(p.this.first_day, p.this.last_day)}</div>
          </div>
          <Button size="sm" onClick={exportThis} disabled={!!busy}>{t('Export database…')}</Button>
        </div>

        <div className="pcs-row">
          <div>
            <div className="text-strong">{t('Sync folder')}</div>
            <div className="text-small faint">
              {p.sync_dir
                ? <>{p.sync_dir}{p.last_sync ? ` · ${t('last synced {when}', { when: dateTime(p.last_sync) })}` : ''}</>
                : t('Point every PC at one folder (OneDrive, Dropbox, a NAS, a USB stick) and each keeps the others up to date, every six hours. Katsudō sends nothing anywhere; your sync tool carries the files.')}
            </div>
          </div>
          <div className="row">
            {p.sync_dir && <Button size="sm" variant="primary" onClick={syncNow} disabled={!!busy}>{busy === 'sync' ? t('Syncing…') : t('Sync now')}</Button>}
            <Button size="sm" onClick={chooseFolder} disabled={!!busy}>{p.sync_dir ? t('Change folder…') : t('Choose folder…')}</Button>
            {p.sync_dir && <Button size="sm" variant="ghost" onClick={stop} disabled={!!busy}>{t('Stop')}</Button>}
          </div>
        </div>

        {p.others.map((o) => (
          <div key={o.device} className="pcs-row">
            <div>
              <div className="text-strong">{o.name}</div>
              <div className="text-small faint">{range(o.first_day, o.last_day)}{o.imported_at ? ` · ${t('brought in {when}', { when: dateTime(o.imported_at) })}` : ''}</div>
            </div>
            <Button size="sm" variant="ghost" onClick={() => remove(o.device, o.name)} disabled={!!busy}>{t('Remove')}</Button>
          </div>
        ))}
        {message && <p className="text-small pcs-message" role="status">{message}</p>}
      </div>
    </Panel>
  );
}
