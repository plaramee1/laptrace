import { describe, expect, it } from 'vitest';
import { lastRun, remoteProblem, type Status } from './backup';

describe('remoteProblem', () => {
  it('accepts host:folder, an absolute folder, or nothing', () => {
    for (const ok of ['', 'nas:laptrace-backups', 'user@nas.local:Backups/laptrace', 'nas:~/lt', '/mnt/nas/laptrace']) expect(remoteProblem(ok)).toBeNull();
  });
  it('refuses anything a shell could read as more', () => {
    for (const bad of ['nas', '-oProxyCommand=x:y', 'nas:a b', 'nas:$(rm)', 'nas:a;b', '/mnt/../etc', 'a:b:c', 'relative/dir', 'nas:']) expect(remoteProblem(bad)).not.toBeNull();
  });
});

describe('lastRun', () => {
  const now = 1_800_000_000_000;
  const s = (o: Partial<Status>): Status => ({ at_ms: now - 3 * 3600_000, file: 'laptrace-20261202-043038.db.gz', bytes: 7 << 20, error: '', removed: [], remote: null, ...o });
  it('says where the copy went', () => {
    expect(lastRun(null)).toBe('No run recorded yet.');
    expect(lastRun(s({}), now)).toBe('Last run 3 h ago: laptrace-20261202-043038.db.gz, 7 MB, local only');
    expect(lastRun(s({ remote: { target: 'nas:lt', ok: true, error: '' } }), now)).toBe('Last run 3 h ago: laptrace-20261202-043038.db.gz, 7 MB, copied to nas:lt');
    expect(lastRun(s({ remote: { target: 'nas:lt', ok: false, error: 'Permission denied' } }), now)).toContain('copy to nas:lt failed: Permission denied');
    expect(lastRun(s({ error: 'no database', file: '' }), now)).toBe('Last run 3 h ago failed: no database');
  });
});
