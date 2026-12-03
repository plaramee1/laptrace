import { describe, expect, it } from 'vitest';
import { countLine, etaLine, going, parseEdit, registeredIds, statusLine, type RegCar, type RegProgress } from './registercars';

const cars: RegCar[] = [{ id: 'a', name: 'Abarth', registered: false }, { id: 'b', name: 'BMW', registered: true }, { id: 'c', name: 'Caterham', registered: false }];
const prog = (o: Partial<RegProgress> = {}): RegProgress => ({ started_ms: 0, total: 2, done: [], car: null, car_name: null, doing: 'Drive', keys_sent: 0, stopped: null, finished: false, log: null, notes: [], ...o });
const done = (id: string) => ({ id, name: id, guid: 'g' });

describe('register all cars', () => {
  it('counts the cars, with those done in the run', () => {
    expect(countLine(cars, null)).toBe('1 of 3 cars registered · 2 to do');
    expect(countLine(cars, prog({ done: [done('a')] }))).toBe('2 of 3 cars registered · 1 to do');
    expect(countLine(cars, prog({ done: [done('a'), done('b'), done('c')] }))).toBe('3 of 3 cars registered');
    expect([...registeredIds(cars, prog({ done: [done('b')] }))]).toEqual(['b']);
  });

  it('says what it does and why it stopped', () => {
    expect(statusLine(null)).toBe('');
    expect(statusLine(prog({ doing: 'Switch to EVO now: keys in 5 s' }))).toBe('Switch to EVO now: keys in 5 s…');
    expect(statusLine(prog({ car: 'a', car_name: 'Abarth', doing: 'Car list opens' }))).toBe('1 of 2: Abarth. Car list opens…');
    expect(statusLine(prog({ car_name: 'Caterham', done: [done('a')], finished: true, stopped: 'You touched a wheel button.' }))).toBe('Stopped on Caterham: You touched a wheel button. 1 of 2 done; Start goes on from there.');
    expect(statusLine(prog({ done: [done('a'), done('c')], finished: true, keys_sent: 12 }))).toBe('Finished: 2 of 2 done, 12 keys sent.');
    expect([going(null), going(prog()), going(prog({ finished: true }))]).toEqual([false, true, false]);
  });

  it('estimates the time left', () => {
    expect(etaLine(prog({ total: 66, done: [done('a')] }), 20_000)).toBe('');
    expect(etaLine(prog({ total: 66, done: [done('a'), done('b')] }), 40_000)).toBe('about 21 min left');
    expect(etaLine(prog({ total: 3, done: [done('a'), done('b')] }), 40_000)).toBe('under a minute left');
    expect(etaLine(prog({ total: 3, done: [done('a'), done('b')], finished: true }), 40_000)).toBe('');
  });

  it('checks the edited settings', () => {
    expect(() => parseEdit('{')).toThrow(/Not JSON/);
    expect(() => parseEdit('{"columns": 3}')).toThrow(/car/);
    expect(parseEdit('{"columns": 3, "car": [{"goto": true}]}').columns).toBe(3);
  });
});
