// AC Rally on the live maps and the damage card (#76 follow-up).
//
// A stage is point to point: the line is not a loop, so the maps mark where it
// starts and where it finishes. The game writes (0, 0, 0) before the car is
// placed; those points are left out so the line has no spike to the origin.
// AC Rally never writes carDamage (acr.exe's physics writer leaves it zero), so
// the damage card says so instead of showing "OK".

import './rallymap.css';

export type Pt = [number, number];

export const isRally = (s: { game?: string | null } | null | undefined): boolean => s?.game === 'rally';

/** Drop the (0, 0) placeholders. */
export function stageLine(pts: Pt[]): Pt[] {
  return pts.filter(([x, z]) => x !== 0 || z !== 0);
}

/** Start (green "S") and finish (chequered "F") at the two ends of a stage line. */
export function drawStageEnds(ctx: CanvasRenderingContext2D, line: Pt[], P: (x: number, z: number) => Pt, r = 7): void {
  if (line.length < 2) return;
  const [sx, sy] = P(...line[0]);
  const [fx, fy] = P(...line[line.length - 1]);
  ctx.save();
  ctx.lineWidth = 2;
  ctx.strokeStyle = '#0b0e12';
  ctx.fillStyle = '#3ecf7a';
  ctx.beginPath(); ctx.arc(sx, sy, r, 0, Math.PI * 2); ctx.fill(); ctx.stroke();

  for (let i = 0; i < 4; i++) {
    ctx.fillStyle = (i === 0 || i === 3) ? '#ffffff' : '#0b0e12';
    ctx.fillRect(fx - r + (i % 2) * r, fy - r + Math.floor(i / 2) * r, r, r);
  }
  ctx.strokeStyle = '#ffffff'; ctx.lineWidth = 1;
  ctx.strokeRect(fx - r, fy - r, 2 * r, 2 * r);
  ctx.fillStyle = '#0b0e12'; ctx.font = `bold ${Math.round(r * 1.3)}px system-ui`; ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
  ctx.fillText('S', sx, sy + 0.5);

  ctx.restore();
}

/** What the damage card shows for AC Rally. */
export function rallyDamageHtml(): string {
  return '<div class="rm-nodmg">Not published by AC Rally</div>';
}
