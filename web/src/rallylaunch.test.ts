import { describe, expect, it } from 'vitest';
import {
  armPlan, driven, filterCars, filterStages, firstPick, fromRecent, groups, initials, menuHint, notesLine, rallies, rallySteps, recordedFor, stageTitle,
  type RallyCar, type RallyRecent, type RallyStage, type RallyStatus,
} from './rallylaunch';

const stage = (id: string, location: string, rally: string, name: string, variant: string, surface: string): RallyStage => ({ id, location, rally, name, variant, surface });
const stages: RallyStage[] = [
  stage('MonteCarloS1Bollene/PraDAlart', 'MonteCarloS1Bollene', 'Monte Carlo', 'La Bollène', "Pra d'Alart", 'tarmac'),
  stage('MonteCarloS2Sisteron/Sisteron_FF', 'MonteCarloS2Sisteron', 'Monte Carlo', 'Sisteron', 'Full, forward', 'tarmac'),
  stage('SwedenS1Vargasen/Vargasen_C1F', 'SwedenS1Vargasen', 'Sweden', 'Värgåsen', 'Cut 1, forward', 'snow'),
];
const cars: RallyCar[] = [
  { id: 'LanciaStratos', name: 'Lancia Stratos HF', group: 'Group 4' },
  { id: 'AudiQuattro', name: 'Audi Quattro', group: 'Group 4' },
  { id: 'HyundaiI20', name: 'Hyundai i20 N Rally2', group: 'Rally2' },
];
const rec = (track: string, car: string, o: Partial<RallyRecent> = {}): RallyRecent => ({
  track, layout: '', car, runs: 1, best_ms: null, last: 1, length_m: 9000, stage: null, location: null, car_id: null, ...o,
});
const s: RallyStatus = {
  found: true, from_manifest: true, running: false, busy: null, launched_at: null, stages, cars,
  recent: [
    rec('Monte Carlo Pra d\'Alart', 'Lancia Stratos', { runs: 3, best_ms: 300_000, stage: 'MonteCarloS1Bollene/PraDAlart', location: 'MonteCarloS1Bollene', car_id: 'LanciaStratos' }),
    rec('Sweden Vargasen', 'Audi Quattro', { runs: 2, best_ms: 250_000, location: 'SwedenS1Vargasen', car_id: 'AudiQuattro' }),
  ],
};

describe('the AC Rally pick', () => {
  it('continues from the newest run', () => {
    expect(firstPick(s)).toEqual({ track: "Monte Carlo Pra d'Alart", layout: '', carName: 'Lancia Stratos', stage: 'MonteCarloS1Bollene/PraDAlart', car: 'LanciaStratos' });
    expect(firstPick({ ...s, recent: [] })).toEqual({});
    // an unmatched run keeps its recorded names
    expect(fromRecent(s.recent[1])).toEqual({ track: 'Sweden Vargasen', layout: '', carName: 'Audi Quattro', car: 'AudiQuattro' });
  });

  it('finds the recorded stage for its pace notes', () => {
    expect(recordedFor({ track: 'X', layout: 'L' }, s.recent)).toEqual({ track: 'X', layout: 'L' });
    expect(recordedFor({ stage: 'MonteCarloS1Bollene/PraDAlart' }, s.recent)).toEqual({ track: "Monte Carlo Pra d'Alart", layout: '' });
    expect(recordedFor({ stage: 'SwedenS1Vargasen/Vargasen_C1F' }, s.recent)).toBeNull();
  });

  it('says what to pick in the menu', () => {
    expect(menuHint(stages[2], cars[1], {})).toBe('AC Rally opens at its menu: pick Single Stage, Sweden · Värgåsen, Cut 1, forward, and the Audi Quattro.');
    expect(menuHint(undefined, undefined, { track: 'Sweden Vargasen', carName: 'Audi Quattro' })).toBe('AC Rally opens at its menu: pick Single Stage, Sweden Vargasen, and the Audi Quattro.');
    expect(menuHint(undefined, undefined, {})).toBe('AC Rally opens at its menu: pick a stage and a car there.');
  });

  it('pace-notes line', () => {
    expect(notesLine(null, null)).toContain('first finished run');
    expect(notesLine({ track: 'Sweden Vargasen' }, 14)).toBe('14 pace notes for Sweden Vargasen, from your best run.');
    expect(notesLine({ track: 'Sweden Vargasen' }, 0)).toContain('no notes');
  });

  it('arms only what differs', () => {
    expect(armPlan({ codriver: false, shakers: true }, { codriver: true, shakers: true })).toEqual([['codriver', true]]);
    expect(armPlan({ codriver: true, shakers: true }, { codriver: false, shakers: false })).toEqual([['codriver', false], ['shakers', false]]);
    expect(armPlan({ codriver: true, shakers: false }, { codriver: true, shakers: false })).toEqual([]);
  });
});

describe('the catalogue', () => {
  it('groups and filters', () => {
    expect(rallies(stages)).toEqual([['Monte Carlo', 2], ['Sweden', 1]]);
    expect(groups(cars)).toEqual([['Group 4', 2], ['Rally2', 1]]);
    expect(filterStages(stages, 'Monte Carlo', '').map((x) => x.id)).toEqual(['MonteCarloS1Bollene/PraDAlart', 'MonteCarloS2Sisteron/Sisteron_FF']);
    expect(filterStages(stages, '', 'snow cut').map((x) => x.location)).toEqual(['SwedenS1Vargasen']);
    expect(filterCars(cars, 'Group 4', 'audi').map((x) => x.id)).toEqual(['AudiQuattro']);
    expect(stageTitle(stages[1])).toBe('Sisteron · Full, forward');
    expect(stageTitle({ ...stages[1], variant: '' })).toBe('Sisteron');
  });

  it('counts runs per stage, location and car', () => {
    const d = driven(s.recent);
    expect(d.stage.get('MonteCarloS1Bollene/PraDAlart')).toEqual({ runs: 3, best: 300_000 });
    expect(d.location.get('SwedenS1Vargasen')).toBe(2);
    expect(d.car.get('AudiQuattro')).toBe(2);
    expect(d.stage.size).toBe(1);
  });

  it('initials for picture-less cards', () => {
    expect(initials('Lancia Stratos HF')).toBe('LSH');
    expect(initials('Värgåsen Cut 1, forward')).toBe('VC1');
  });

  it('steps go on with AC Rally live', () => {
    expect(rallySteps(null, false, null).map((x) => x[1])).toEqual([false, false, false]);
    expect(rallySteps(1, false, { connected: true, game: 'rally', graphics: { status: 2 } }).map((x) => x[1])).toEqual([true, true, true]);
    expect(rallySteps(1, false, { connected: true, game: 'evo', graphics: { status: 2 } }).map((x) => x[1])).toEqual([true, false, false]);
  });
});
