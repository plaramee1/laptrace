import { describe, expect, it } from 'vitest';
import { anyRunning, changedFolders, envState, gameChip, shouldRedirect, type Env, type Game } from './firstrun';

const game = (p: Partial<Game>): Game => ({ id: 'ac', name: 'Assetto Corsa', var: 'LAPTRACE_AC_ROOT', install: 'C:\\x', found: true, from: 'steam', docs: null, ...p });
const env = (p: Partial<Env>): Env => ({ id: 'ml', name: 'ML driver', what: '', dir: 'C:\\d\\venv-ml', ready: false, requirements: 'C:\\p\\ml\\requirements.txt', job: null, ...p });
const py = { cmd: ['py', '-3.12'], version: '3.12.7' };

describe('firstrun', () => {
  it('redirects a fresh install from the home page only', () => {
    expect(shouldRedirect({ needed: true }, '')).toBe(true);
    expect(shouldRedirect({ needed: true }, '#/')).toBe(true);
    expect(shouldRedirect({ needed: true }, '#/laps')).toBe(false);
    expect(shouldRedirect({ needed: false }, '')).toBe(false);
  });

  it('labels games', () => {
    expect(gameChip(game({}))).toEqual({ text: 'Found', cls: 'gain' });
    expect(gameChip(game({ from: 'set' })).text).toBe('Found (your folder)');
    expect(gameChip(game({ found: false })).cls).toBe('warn');
  });

  it('says what an install can do next', () => {
    expect(envState(env({}), py)).toMatchObject({ text: 'Not installed', button: 'Install' });
    expect(envState(env({}), null)).toMatchObject({ text: 'Needs Python 3', button: null });
    expect(envState(env({ requirements: null }), py).button).toBeNull();
    expect(envState(env({ ready: true }), py)).toMatchObject({ text: 'Installed', button: 'Reinstall' });
    const running = env({ job: { state: 'running', step: 'Updating pip', tail: [], log: 'x' } });
    expect(envState(running, py)).toMatchObject({ text: 'Updating pip', button: null });
    expect(envState(env({ job: { state: 'failed', step: 'Making the venv', tail: ['boom'], log: 'x' } }), py)).toMatchObject({ text: 'Failed at: Making the venv', button: 'Try again' });
    expect(anyRunning({ envs: [env({}), running] })).toBe(true);
    expect(anyRunning({ envs: [env({})] })).toBe(false);
  });

  it('sends only the folders that changed', () => {
    const saved = { LAPTRACE_AC_ROOT: 'D:\\AC' };
    expect(changedFolders({ saved }, { LAPTRACE_AC_ROOT: ' D:\\AC ', LAPTRACE_EVO_DIR: '' })).toEqual({});
    expect(changedFolders({ saved }, { LAPTRACE_AC_ROOT: '', LAPTRACE_EVO_DIR: 'E:\\EVO' })).toEqual({ LAPTRACE_AC_ROOT: '', LAPTRACE_EVO_DIR: 'E:\\EVO' });
  });
});
