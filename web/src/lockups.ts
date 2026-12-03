// Lock-ups and wheelspin (#52): markers on the compare page's track map and a
// line in each corner card. The server detects them per wheel while the lap is
// driven and lists them with the lap as `events` (absent when the game sent no
// wheel speeds).

import './lockups.css';

export interface WheelEvent {
  /** Lap position 0..1 where it started. */
  pos: number;
  /** 0 FL, 1 FR, 2 RL, 3 RR. */
  wheel: number;
  kind: 'lock' | 'spin';
  speed_kmh: number;
  duration_ms: number;
  x: number;
  z: number;
}

export const WHEEL = ['FL', 'FR', 'RL', 'RR'];
export const A_COLOR = '#4c9aff';
export const B_COLOR = '#ff8b3d';

/** A lap's events: undefined when it was not measured (old lap, no wheel data, the ideal lap). */
export function eventsOf(lap: { id: number; events?: WheelEvent[] | null }): WheelEvent[] | undefined {
  return lap.id < 0 ? undefined : lap.events ?? undefined;
}

/** Events that started between `fromD` and `toD` metres into the lap. */
export function eventsIn(events: WheelEvent[], fromD: number, toD: number, trackLen: number): WheelEvent[] {
  return events.filter((e) => {
    // A lap can start a hair before the line (pos 0.999): that is distance 0.
    const d = e.pos > 0.98 && fromD < 0.02 * trackLen ? 0 : e.pos * trackLen;
    return d >= fromD && d < toD;
  });
}

/** "FL lock-up 0.30 s at 182 km/h" */
export function describe(e: WheelEvent): string {
  const what = e.kind === 'lock' ? 'lock-up' : 'wheelspin';
  return `${WHEEL[e.wheel] ?? '?'} ${what} ${(e.duration_ms / 1000).toFixed(2)} s at ${Math.round(e.speed_kmh)} km/h`;
}

/** A lap's events in a corner, as one short phrase: "lock-up FL×2 FR, longest 0.26 s from 196 km/h". */
export function summary(events: WheelEvent[] | undefined): string {
  if (!events) return 'not measured';
  if (events.length === 0) return 'none';
  const parts: string[] = [];
  for (const kind of ['lock', 'spin'] as const) {
    const ev = events.filter((e) => e.kind === kind);
    if (!ev.length) continue;
    const wheels = [0, 1, 2, 3]
      .map((w) => [w, ev.filter((e) => e.wheel === w).length] as const)
      .filter(([, n]) => n > 0)
      .map(([w, n]) => `${WHEEL[w]}${n > 1 ? '×' + n : ''}`)
      .join(' ');
    const longest = ev.reduce((m, e) => (e.duration_ms > m.duration_ms ? e : m));
    parts.push(`${kind === 'lock' ? 'lock-up' : 'wheelspin'} ${wheels}, longest ${(longest.duration_ms / 1000).toFixed(2)} s from ${Math.round(longest.speed_kmh)} km/h`);
  }
  return parts.join('; ');
}

/**
 * Draw lap A's and lap B's events on the track map: a ring for a lock-up, a
 * triangle for wheelspin, in the lap's colour. `project` maps world x/z to the
 * canvas (CSS pixels).
 */
export function drawWheelMarkers(
  ctx: CanvasRenderingContext2D,
  project: (x: number, z: number) => [number, number],
  a: WheelEvent[] | undefined,
  b: WheelEvent[] | undefined,
): number {
  let n = 0;
  // A's markers a size up, so both show where the laps did the same thing.
  for (const [events, color, size] of [[a, A_COLOR, 1.5], [b, B_COLOR, 1]] as const) {
    for (const e of events ?? []) {
      const [px, py] = project(e.x, e.z);
      if (!Number.isFinite(px) || !Number.isFinite(py)) continue;
      ctx.lineWidth = 2.5;
      ctx.strokeStyle = '#0e1116';
      ctx.fillStyle = color;
      ctx.beginPath();
      if (e.kind === 'lock') {
        ctx.arc(px, py, 5 * size, 0, Math.PI * 2);
        ctx.stroke();
        ctx.lineWidth = 2;
        ctx.strokeStyle = color;
        ctx.beginPath();
        ctx.arc(px, py, 5 * size, 0, Math.PI * 2);
        ctx.stroke();
      } else {
        ctx.moveTo(px, py - 6 * size);
        ctx.lineTo(px + 5.5 * size, py + 4 * size);
        ctx.lineTo(px - 5.5 * size, py + 4 * size);
        ctx.closePath();
        ctx.stroke();
        ctx.fill();
      }
      n++;
    }
  }
  return n;
}

/** Legend under the map; empty when neither lap has events. */
export function wheelLegend(a: WheelEvent[] | undefined, b: WheelEvent[] | undefined): HTMLElement {
  const box = document.createElement('div');
  box.className = 'muted hint lockups-legend';
  const count = (ev: WheelEvent[] | undefined, k: 'lock' | 'spin') => ev?.filter((e) => e.kind === k).length ?? 0;
  if (!a?.length && !b?.length) {
    if (a || b) box.textContent = 'No lock-ups or wheelspin.';
    return box;
  }
  const part = (label: string, ev: WheelEvent[] | undefined, color: string) => {
    const s = document.createElement('span');
    s.style.color = color;
    s.textContent = ev ? `${label}: ${count(ev, 'lock')} lock-up${count(ev, 'lock') === 1 ? '' : 's'}, ${count(ev, 'spin')} wheelspin` : `${label}: not measured`;
    return s;
  };
  box.append('○ lock-up  △ wheelspin  ·  ', part('A', a, A_COLOR), '  ·  ', part('B', b, B_COLOR));
  return box;
}

/** The corner card's text: what each lap's wheels did between `fromD` and `toD` (null: nothing). */
export function cornerWheelsText(
  fromD: number,
  toD: number,
  trackLen: number,
  a: WheelEvent[] | undefined,
  b: WheelEvent[] | undefined,
): string | null {
  if (!a && !b) return null;
  const inA = a && eventsIn(a, fromD, toD, trackLen);
  const inB = b && eventsIn(b, fromD, toD, trackLen);
  if (!inA?.length && !inB?.length) return null;
  return `Wheels: B ${summary(inB)} · A ${summary(inA)}`;
}

/** The corner card's line, or an empty span. */
export function cornerWheels(fromD: number, toD: number, trackLen: number, a: WheelEvent[] | undefined, b: WheelEvent[] | undefined): HTMLElement {
  const text = cornerWheelsText(fromD, toD, trackLen, a, b);
  const box = document.createElement(text ? 'div' : 'span');
  if (text) {
    box.className = 'facts lockups-card';
    box.textContent = text;
  }
  return box;
}
