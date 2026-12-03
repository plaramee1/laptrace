import { describe, expect, it } from 'vitest';
import { sortChecks, stateDetail, stateLabel, writesOk, type GuardView } from './evoguard';

const view = (o: Partial<GuardView> = {}): GuardView => ({ build: '25170311', state: 'verified', writes: true, why: null, verified_at: 0, verified: [{ build: '25170311', at_ms: 0 }], checks: [], ...o });

describe('EVO update guard', () => {
  it('lets the launcher write only when the server says so', () => {
    expect(writesOk(view())).toBe(true);
    expect(writesOk(view({ state: 'failed', writes: false }))).toBe(false);
    expect(writesOk(null)).toBe(true);
  });

  it('says how a build was verified', () => {
    expect(stateLabel(view())).toBe('Verified');
    expect(stateDetail(view())).toBe('This is the build laptrace was made on');
    expect(stateDetail(view({ verified_at: 5 }), () => 'Dec 9')).toBe("laptrace's checks passed on it on Dec 9");
  });

  it('counts checks that fail now on a verified build', () => {
    const checks = [{ what: 'Race save', ok: false, detail: 'gone' }, { what: 'Garage save', ok: true, detail: '' }];
    expect(stateDetail(view({ checks }))).toBe('This is the build laptrace was made on; 1 of 2 checks fail now');
  });

  it('gives the server\'s reason when it may not write', () => {
    const v = view({ state: 'failed', writes: false, why: 'EVO was updated.' });
    expect(stateLabel(v)).toBe('Not verified');
    expect(stateDetail(v)).toBe('EVO was updated.');
  });

  it('lists failed checks first', () => {
    const c = (what: string, ok: boolean) => ({ what, ok, detail: '' });
    expect(sortChecks([c('a', true), c('b', false), c('c', true)]).map((x) => x.what)).toEqual(['b', 'a', 'c']);
  });
});
