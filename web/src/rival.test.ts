import { describe, expect, it } from 'vitest';
import { carAhead, rivalHtml, sectorDiffs } from './rival';

const car = (index: number, name: string, pos: number, s: number[]) => ({ index, name, race_position: pos, last_splits: s });
const race = (cars: ReturnType<typeof car>[], player = 0, session_type = 3) => ({ player, session_type, cars });

describe('race pace against the car ahead', () => {
  it('takes the car directly ahead in the race order', () => {
    const c = race([car(1, 'Ayrton', 1, [1, 1, 1]), car(0, 'Tester', 2, [1, 1, 1]), car(2, 'Alain', 3, [1, 1, 1])]);
    expect(carAhead(c)?.ahead.name).toBe('Ayrton');
    expect(carAhead(race(c.cars, 1))).toBeNull(); // the leader has nobody ahead
    expect(carAhead(race(c.cars, 0, 1))).toBeNull(); // not a race
    expect(carAhead(null)).toBeNull(); // no cars feed (EVO)
  });
  it('subtracts sector by sector, negative when you are faster', () => {
    expect(sectorDiffs([30_000, 29_700, 0], [30_100, 29_500, 30_000])).toEqual([-100, 200, null]);
  });
  it('marks your faster sectors green', () => {
    const html = rivalHtml(race([car(1, 'Ayrton <3>', 1, [30_100, 29_500, 30_000]), car(0, 'Tester', 2, [30_000, 29_700, 30_000])]));
    expect(html).toContain('Ayrton &lt;3&gt;');
    expect(html).toMatch(/rv-sec faster"><span class="muted">S1<\/span> <b>−0\.10/);
    expect(html).toMatch(/rv-sec slower"><span class="muted">S2<\/span> <b>\+0\.20/);
    expect(html).toContain('±0.00');
    expect(rivalHtml(race([car(0, 'Tester', 1, [1, 1, 1])]))).toBe('');
  });
});
