import { useState } from 'react';
import { ask } from '@tauri-apps/plugin-dialog';
import { revealItemInDir } from '@tauri-apps/plugin-opener';
import { api, type BackupInfo } from '../api';
import { Badge, Button, Panel, Switch } from '../ds/katsudo';
import { bytesText, dateTime, useData } from '../lib';
import { key, t } from '../words';
import { backupKind } from '../saved';

export function Backups({ dataDir }: { dataDir: string }) {
  const list = useData(api.backups, [], 30000);
  const settings = useData(api.settings, []);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const items = list.data ?? [];
  const last = items.find((b) => b.kind === 'nightly' || b.kind === 'manual') ?? items[0];

  const backupNow = async () => {
    setBusy('backup');
    setMessage(null);
    try {
      const b = await api.backupNow();
      setMessage(b.verified ? t('Backed up and verified: {file}', { file: b.file }) : b.note ? t('Backed up, but verification failed: {why}', { why: b.note }) : t('Backed up, but verification failed: the copy couldn’t be read back'));
    } catch (e) {
      setMessage(String(e));
    }
    setBusy(null);
    list.reload();
  };

  const restore = async (b: BackupInfo) => {
    const ok = await ask(
      t('Restore the snapshot from {when}? Its settings come back too: window title recording, private browsing and the sync folder go back to how they were then. The current database is backed up first, so this can be undone. If it is damaged, the damaged file is kept instead.', { when: dateTime(b.created_at) }),
      { title: t('Restore backup'), kind: 'warning', okLabel: t('Restore {when}', { when: dateTime(b.created_at) }), cancelLabel: t('Cancel') },
    );
    if (!ok) return;
    setBusy(b.file);
    try {
      const damaged = await api.restore(b.file);
      setMessage(damaged
        ? t('Restored {when}. The database was damaged. The damaged file is kept beside it as {file}. Reloading…', { when: dateTime(b.created_at), file: damaged })
        : t('Restored {when}. The previous state was saved as a pre-restore backup. Reloading…', { when: dateTime(b.created_at) }));
      // Everything on screen, the era and settings included, was read from the old database.
      window.setTimeout(() => window.location.reload(), damaged ? 6000 : 1500);
    } catch (e) {
      setMessage(String(e));
    }
    setBusy(null);
    list.reload();
  };

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1 className="display-lg">{t('Backups')}</h1>
          <p className="counter-lg">{last ? t(last.verified ? key('Last backup {when} · verified') : key('Last backup {when} · not verified'), { when: dateTime(last.created_at) }) : t('No backup yet')}</p>
        </div>
        <div className="page-tools">
          <Button icon="backup" onClick={backupNow} disabled={busy !== null}>{busy === 'backup' ? t('Backing up…') : t('Back up now')}</Button>
          <Button variant="ghost" icon="database" onClick={() => revealItemInDir(dataDir + '\\backups')}>{t('Show folder')}</Button>
        </div>
      </div>
      {message && <p className="text-body muted">{message}</p>}
      <Panel title={t('Schedule')}>
        {settings.data && (
          <Switch
            defaultChecked={settings.data.nightly_backup}
            label={t('Daily backup')}
            hint={t('A verified snapshot every 24 hours. Keeps 14 daily and 8 weekly snapshots; imports and restores add a safety snapshot first.')}
            onChange={(v) => api.setSetting('nightly_backup', String(v))}
          />
        )}
      </Panel>
      <Panel title={t('Snapshots')} flush>
        {items.length ? (
          <table className="table">
            <thead>
              <tr><th className="kt-label">{t('Taken')}</th><th className="kt-label">{t('Kind')}</th><th className="kt-label">{t('Size')}</th><th className="kt-label">{t('Check')}</th><th /></tr>
            </thead>
            <tbody>
              {items.map((b) => (
                <tr key={b.file}>
                  <td className="data-md">{dateTime(b.created_at)}</td>
                  <td><Badge>{backupKind(b.kind)}</Badge></td>
                  <td className="data-md">{bytesText(b.size)}</td>
                  <td>{b.verified ? <Badge tone="success" dot>{t('Verified')}</Badge> : <Badge tone="danger" dot>{t('Failed')}</Badge>}</td>
                  <td className="actions">
                    <Button size="sm" disabled={busy !== null} onClick={() => restore(b)}>{busy === b.file ? t('Restoring…') : t('Restore…')}</Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <div className="empty"><p className="text-body">{t('No snapshots yet. The first daily backup runs a minute after Katsudō starts.')}</p></div>
        )}
      </Panel>
    </div>
  );
}
