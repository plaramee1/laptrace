// Setup comparison: AC setup INI values (parsed by the server) side by side.

export interface LapSetup {
  text: string | null;
  values: Record<string, string> | null;
  incar: InCar | null;
}

export interface InCar {
  brake_bias: number;
  tc: number;
  abs: number;
  engine_brake: number;
  tc_modes: number;
  abs_modes: number;
  engine_brake_count: number;
  fuel_per_lap: number;
  fuel: number;
}

const WHEEL: Record<string, string> = { LF: 'FL', RF: 'FR', LR: 'RL', RR: 'RR' };
const NAMES: Record<string, string> = {
  PRESSURE: 'Tyre pressure', CAMBER: 'Camber', TOE_OUT: 'Toe', SPRING_RATE: 'Spring rate', ROD_LENGTH: 'Ride height (rod)',
  DAMP_BUMP: 'Bump', DAMP_REBOUND: 'Rebound', DAMP_FAST_BUMP: 'Fast bump', DAMP_FAST_REBOUND: 'Fast rebound',
  ARB_FRONT: 'Anti-roll bar front', ARB_REAR: 'Anti-roll bar rear', FRONT_BIAS: 'Brake bias', BRAKE_POWER_MULT: 'Brake power',
  FUEL: 'Fuel', ABS: 'ABS', TRACTION_CONTROL: 'Traction control', ENGINE_LIMITER: 'Engine limiter',
  DIFF_POWER: 'Diff power', DIFF_COAST: 'Diff coast', DIFF_PRELOAD: 'Diff preload', FINAL_GEAR_RATIO: 'Final drive',
  TYRES: 'Tyre compound', TURBO_0: 'Turbo boost', PACKER_RANGE: 'Packers', BUMP_STOP_RATE: 'Bump stop rate',
};

/** "PRESSURE_LF" → "Tyre pressure FL", "WING_1" → "Wing 1", "INTERNAL_GEAR_3" → "Gear 3". */
export function prettySetupKey(key: string): string {
  const m = key.match(/^(.*)_(LF|RF|LR|RR)$/);
  const [base, wheel] = m ? [m[1], WHEEL[m[2]]] : [key, ''];
  let name = NAMES[base];
  if (!name) {
    const g = base.match(/^INTERNAL_GEAR_(\d+)$/);
    const w = base.match(/^WING_(\d+)$/);
    name = g ? `Gear ${g[1]}` : w ? `Wing ${w[1]}` : base.toLowerCase().replace(/_/g, ' ').replace(/^./, (c) => c.toUpperCase());
  }
  return wheel ? `${name} ${wheel}` : name;
}

export interface SetupDiff {
  changed: Array<{ key: string; name: string; a: string | undefined; b: string | undefined }>;
  same: number;
}

/** Settings that differ between two setups (metadata like CAR.MODEL ignored). */
export function diffSetups(a: Record<string, string>, b: Record<string, string>): SetupDiff {
  const keys = [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((k) => !k.includes('.')).sort();
  const changed = keys.filter((k) => a[k] !== b[k]).map((k) => ({ key: k, name: prettySetupKey(k), a: a[k], b: b[k] }));
  return { changed, same: keys.length - changed.length };
}
