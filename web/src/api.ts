export interface Lap {
  id: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  lap_number: number;
  lap_ms: number;
  sector_ms: number[];
  valid: boolean;
  /** 'partial' = recording started mid-lap (server restart): like an out lap, never counted. */
  kind: 'timed' | 'outlap' | 'partial';
  invalid_reason: string | null;
  track_length_m: number;
  sample_count: number;
  recorded_at: number;
  personal_best: boolean;
  has_setup: boolean;
  driver: string;
  /** "player", "ai", "remote", or "import" (a lap file someone shared). */
  source: string;
  /** Why another driver's lap was kept: "fastest", "winner", "race" (space-separated). */
  tag: string | null;
  tyres?: TyreSummary | null;
}

/** Start, end and highest value per wheel: FL, FR, RL, RR. */
export interface WheelRange {
  start: number[];
  end: number[];
  max: number[];
}

/** Tyre and brake figures over one lap (#36); a quantity the game did not report is null. */
export interface TyreSummary {
  psi: WheelRange | null;
  core_c: WheelRange | null;
  /** Wear at the end of the lap (AC: 100 = new). */
  wear_end: number[] | null;
  brake_max_c: number[] | null;
}

export interface LapSamples {
  t_ms: number[];
  pos: number[];
  speed_kmh: number[];
  gas: number[];
  brake: number[];
  steer: number[];
  gear: number[];
  rpm: number[];
  x: number[];
  y: number[];
  z: number[];
  tyres_out: number[];
}

async function json<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return r.json() as Promise<T>;
}

export const listLaps = (limit = 500) => json<Lap[]>(`/api/laps?limit=${limit}`);
export const lapSamples = (id: number) => json<LapSamples>(`/api/laps/${id}/samples`);

export const comboKey = (l: Lap) => `${l.game}|${l.track}|${l.layout}|${l.car}`;

export function fmtLap(ms: number): string {
  const m = Math.floor(ms / 60000);
  const s = (ms % 60000) / 1000;
  return `${m}:${s.toFixed(3).padStart(6, '0')}`;
}

export function fmtDelta(ms: number): string {
  const sign = ms > 0 ? '+' : ms < 0 ? '−' : '±';
  return `${sign}${(Math.abs(ms) / 1000).toFixed(3)}`;
}

/** "ks_laguna_seca" → "Laguna Seca"; "ks_porsche_911_gt3_rs" → "Porsche 911 Gt3 Rs". */
export function pretty(id: string): string {
  return id
    .replace(/^(ks|rt|rss|vrc|urd|acf)_/, '')
    .split('_')
    .map((w) => (w.length <= 3 && /\d/.test(w) ? w.toUpperCase() : w.charAt(0).toUpperCase() + w.slice(1)))
    .join(' ');
}

export interface Ideal {
  laps_used: number;
  pb_ms: number | null;
  ideal_ms: number | null;
  segments: Array<{ from_pos: number; to_pos: number; best_ms: number; lap_id: number }>;
  best_sectors_ms: number | null;
  best_sectors: number[];
  lap_segments: number[];
}

export const lapIdeal = (id: number) => json<Ideal>(`/api/laps/${id}/ideal`);

export const lapSetup = (id: number) => json<import('./setup').LapSetup>(`/api/laps/${id}/setup`);
export const idealSamples = (id: number) => json<LapSamples>(`/api/laps/${id}/ideal/samples`);

export interface Settings { keep_all_cars: boolean }
export const getSettings = () => json<Settings>('/api/settings');
export async function putSettings(s: Settings): Promise<Settings> {
  const r = await fetch('/api/settings', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(s) });
  if (!r.ok) throw new Error(`settings: HTTP ${r.status}`);
  return r.json() as Promise<Settings>;
}

/** "you", "Gus Davis · AI", "Max · online", "Ana" (shared lap, badged separately). */
export function driverLabel(l: Lap): string {
  if (l.source === 'player') return 'you';
  if (l.source === 'import') return l.driver || 'friend';
  if (l.source === 'ghost') return l.driver || 'RL driver';
  return `${l.driver || 'driver'}${l.source === 'remote' ? ' · online' : ' · AI'}`;
}

export interface LapStats {
  best_ms: number | null;
  best_lap_id: number | null;
  avg_ms: number | null;
  std_ms: number | null;
}

export interface Session extends LapStats {
  /** Id of the session's first lap. */
  key: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  track_length_m: number;
  start_ms: number;
  end_ms: number;
  lap_count: number;
  valid_laps: number;
}

export interface SessionLap {
  id: number;
  lap_number: number;
  lap_ms: number;
  sector_ms: number[];
  valid: boolean;
  /** 'partial' = recording started mid-lap (server restart): like an out lap, never counted. */
  kind: 'timed' | 'outlap' | 'partial';
  invalid_reason: string | null;
  recorded_at: number;
  /** Litres left at the end of the lap, when the CSP app sent it. */
  fuel: number | null;
  setup_no: number | null;
  /** Null for laps recorded before tyre data was stored. */
  tyres?: TyreSummary | null;
}

export interface SessionDetail extends Session {
  laps: SessionLap[];
  personal_best_id: number | null;
  personal_best_ms: number | null;
  setups: number;
}

export const listSessions = () => json<Session[]>('/api/sessions');
export const getSession = (key: number) => json<SessionDetail>(`/api/sessions/${key}`);

export interface SetupGroup extends LapStats {
  n: number;
  values: Record<string, string>;
  laps: number;
  valid_laps: number;
  first_used: number;
  last_used: number;
}

export interface ComboSetups {
  game: string;
  track: string;
  layout: string;
  car: string;
  setups: SetupGroup[];
  laps_without_setup: number;
  last_driven: number;
}

export const listSetups = () => json<ComboSetups[]>('/api/setups');
