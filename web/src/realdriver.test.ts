import { afterEach, describe, expect, it } from 'vitest';
import data from '../whatsnew.json';
import { entries } from './whatsnew';
import { DRIVING_PRS, LITE_TABS, OFF, liteTabOf, loadFeatures, parseFeatures, realDriverOn, resetFeatures, withoutDriving } from './realdriver';

const reply = (status: number, body: unknown) => (async () => new Response(JSON.stringify(body), { status })) as unknown as typeof fetch;

afterEach(() => resetFeatures());

describe('features', () => {
  it('reads the server answer, anything else is off', () => {
    expect(parseFeatures({ real_driver: true, built: true })).toEqual({ real_driver: true, built: true });
    expect(parseFeatures({ real_driver: 'yes' }).real_driver).toBe(false);
    expect(parseFeatures(null).real_driver).toBe(false);
  });

  it('is off before the answer and when the server has no /api/features', async () => {
    expect(realDriverOn()).toBe(false);
    expect(await loadFeatures(reply(404, 'nope'))).toEqual(OFF);
    expect(realDriverOn()).toBe(false);
    resetFeatures();
    expect(await loadFeatures((async () => { throw new Error('down'); }) as unknown as typeof fetch)).toEqual(OFF);
  });

  it('is on when the server says so, fetched once', async () => {
    let n = 0;
    const f = (async () => { n++; return new Response(JSON.stringify({ real_driver: true, built: true })); }) as unknown as typeof fetch;
    expect((await loadFeatures(f)).real_driver).toBe(true);
    await loadFeatures(f);
    expect(n).toBe(1);
    expect(realDriverOn()).toBe(true);
  });
});

describe('RL page without real-car driving', () => {
  it('has only Learning and Runs', () => {
    expect(LITE_TABS.map((t) => t.id)).toEqual(['learning', 'runs']);
  });

  it('sends a hidden tab to Learning', () => {
    expect(liteTabOf('#/ml-driver/runs')).toBe('runs');
    expect(liteTabOf('#/ml-driver/drive')).toBe('learning');
    expect(liteTabOf('#/ml-driver/setup')).toBe('learning');
    expect(liteTabOf('#/ml-driver')).toBe('learning');
  });
});

describe("What's new without real-car driving", () => {
  const list = entries(data);

  it('drops the driving entries, keeps the rest', () => {
    const off = withoutDriving(list, false);
    expect(off.some((e) => e.pr != null && DRIVING_PRS.has(e.pr))).toBe(false);
    expect(off.length).toBeGreaterThan(0);
    expect(off.find((e) => e.pr === 192)).toBeTruthy(); // its ghost laps stay
    expect(off.find((e) => e.pr === 183)).toBeTruthy(); // training in the simulator stays
    expect(withoutDriving(list, true)).toEqual(list);
  });

  it('keeps entries without a PR', () => {
    expect(withoutDriving([{ title: 'x' }, { pr: 191, title: 'drive' }], false)).toEqual([{ title: 'x' }]);
  });

  it('hides every entry that sends you to drive the car', () => {
    const driving = list.filter((e) => e.try === '#/ml-driver' && e.pr !== 183);
    expect(driving.length).toBeGreaterThan(0);
    for (const e of driving) expect(DRIVING_PRS.has(e.pr!), `PR ${e.pr} ${e.title}`).toBe(true);
  });
});
