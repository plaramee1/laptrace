import { describe, expect, it } from 'vitest';
import { allDone, layoutName, resultText, setupState, type ObsInstall } from './obssetup';

const item = (ok: boolean) => ({ key: 'folder', label: 'Recording folder', ok, detail: '' });
const inst = (ok: boolean, exists = true): ObsInstall => ({ layout: 'linux', dir: '~/.config/obs-studio', exists, items: [item(true), item(ok)] });

describe('OBS setup', () => {
  it('names the layouts', () => {
    expect(layoutName('linux')).toBe('OBS');
    expect(layoutName('flatpak')).toBe('OBS (Flatpak)');
    expect(layoutName('windows')).toBe('OBS (Windows)');
  });

  it('is done only when every item of every OBS folder is', () => {
    expect(allDone({ installs: [inst(true)] })).toBe(true);
    expect(allDone({ installs: [inst(true), inst(false)] })).toBe(false);
    expect(allDone({ installs: [] })).toBe(false);
  });

  it('refuses the files while OBS runs, offers the WebSocket when connected', () => {
    expect(setupState({ running: true, installs: [inst(false)] }, true)).toMatchObject({ files: false, live: true, cls: 'warn' });
    expect(setupState({ running: true, installs: [inst(false)] }, false)).toMatchObject({ files: false, live: false });
    expect(setupState({ running: false, installs: [inst(false)] }, false)).toMatchObject({ files: true, live: false });
    expect(setupState({ running: false, installs: [inst(true)] }, true).cls).toBe('ok');
    expect(setupState({ running: false, installs: [inst(false, false)] }, false).text).toContain('not been started');
  });

  it('says what changed and where the backups are', () => {
    expect(resultText({ changed: [], backups: [] })).toContain('already set up');
    expect(resultText({ changed: ['a', 'b'], backups: ['/o/laptrace-backup/t'] })).toBe('2 OBS files changed. Old ones backed up to /o/laptrace-backup/t. Start OBS.');
    expect(resultText({ changed: ['a'], backups: [] })).toBe('1 OBS file changed. Start OBS.');
  });
});
