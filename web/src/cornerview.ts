// Zoomed corner view: the real road (edges from the game's AI line, or
// approximated from driven laps where a game has none), both
// racing lines, braking and slowest points. Rotated so the car drives up the
// screen (screen-left = driver's left). Wheel / buttons zoom, drag pans.

import type { Resampled } from './compare';
import type { Corner } from './coach';
import type { IdealLayer } from './idealline';

export interface TrackEdges {
  center: [number, number][];
  left: [number, number][];
  right: [number, number][];
  /** AI line per point (edges.rs): distance along it, target speed, radius; and its length. */
  d?: number[];
  speed?: number[];
  radius?: number[];
  length?: number;
  /** Built from driven laps (no AI line for this game): approximate road. */
  approx?: boolean;
  laps?: number;
}

const A = '#4c9aff';
const B = '#ff8b3d';

export function cornerView(c: Corner, ra: Resampled, rb: Resampled, edges: TrackEdges | null, racing?: IdealLayer): HTMLElement {
  const W = 620, H = 480;
  const wrap = document.createElement('div');
  wrap.className = 'cview';
  const canvas = document.createElement('canvas');
  canvas.width = W * 2;
  canvas.height = H * 2;
  canvas.style.width = `${W}px`;
  canvas.style.height = `${H}px`;
  const ctx = canvas.getContext('2d')!;
  const step = ra.d[1] - ra.d[0] || 2;
  const idx = (d: number) => Math.min(ra.d.length - 1, Math.max(0, Math.round(d / step)));

  // Centre on lap A's slowest point; heading from the line around it.
  const apex = idx(c.ref.minSpeedAt);
  const h0 = idx(c.ref.minSpeedAt - 6), h1 = idx(c.ref.minSpeedAt + 6);
  const hx = ra.x[h1] - ra.x[h0], hz = ra.z[h1] - ra.z[h0];
  const rot = -Math.PI / 2 - Math.atan2(hz, hx); // heading → screen up
  const cos = Math.cos(rot), sin = Math.sin(rot);
  const cx = ra.x[apex], cz = ra.z[apex];

  // Scale: the road about an inch (96 CSS px) wide at the apex.
  let roadW = 10;
  if (edges && edges.center.length) {
    let best = 0, bestD = Infinity;
    edges.center.forEach(([x, z], i) => { const dd = (x - cx) ** 2 + (z - cz) ** 2; if (dd < bestD) { bestD = dd; best = i; } });
    const [lx, lz] = edges.left[best], [rx, rz] = edges.right[best];
    roadW = Math.hypot(lx - rx, lz - rz) || 10;
  }
  let k = 96 / roadW;
  let panX = 0, panY = H * 0.08; // apex a little below centre, so more of the exit is visible

  const S = (x: number, z: number): [number, number] => {
    const dx = x - cx, dz = z - cz;
    return [W / 2 + panX + (cos * dx - sin * dz) * k, H / 2 + panY + (sin * dx + cos * dz) * k];
  };

  function path(xs: number[], zs: number[], from: number, to: number) {
    ctx.beginPath();
    for (let i = from; i <= to; i++) { const [px, py] = S(xs[i], zs[i]); if (i === from) ctx.moveTo(px, py); else ctx.lineTo(px, py); }
  }

  function draw() {
    ctx.setTransform(2, 0, 0, 2, 0, 0);
    ctx.fillStyle = '#0b0e12';
    ctx.fillRect(0, 0, W, H);
    const viewR = Math.hypot(W, H) / k; // metres visible from centre, generously
    if (edges) {
      const near = (p: [number, number]) => Math.hypot(p[0] - cx, p[1] - cz) < viewR * 1.5;
      // Road surface: quads between consecutive left/right points near the view.
      ctx.fillStyle = '#2a2f38';
      for (let i = 1; i < edges.left.length; i++) {
        if (!near(edges.center[i])) continue;
        const p = [S(...edges.left[i - 1]), S(...edges.left[i]), S(...edges.right[i]), S(...edges.right[i - 1])];
        ctx.beginPath();
        ctx.moveTo(...p[0]); ctx.lineTo(...p[1]); ctx.lineTo(...p[2]); ctx.lineTo(...p[3]);
        ctx.closePath();
        ctx.fill();
      }
      ctx.strokeStyle = '#c9ced6';
      ctx.lineWidth = 1.5;
      for (const side of [edges.left, edges.right]) {
        ctx.beginPath();
        let open = false;
        side.forEach((p, i) => {
          if (!near(edges.center[i])) { open = false; return; }
          const [px, py] = S(...p);
          if (open) ctx.lineTo(px, py); else { ctx.moveTo(px, py); open = true; }
        });
        ctx.stroke();
      }
    }
    // Turn-in, apex and exit (the reference's), as dashed lines across the road.
    if (edges && c.line) {
      ctx.setLineDash([4, 4]);
      ctx.lineWidth = 1;
      ctx.font = '11px system-ui';
      for (const [p, label] of [[c.line.turnIn, 'turn-in'], [c.line.apex, 'apex'], [c.line.exit, 'exit']] as const) {
        const i = idx(p.d);
        let j = 0, bd = Infinity;
        edges.center.forEach(([x, z], q) => { const dd = (x - ra.x[i]) ** 2 + (z - ra.z[i]) ** 2; if (dd < bd) { bd = dd; j = q; } });
        const [lx, ly] = S(...edges.left[j]), [rx, ry] = S(...edges.right[j]);
        ctx.strokeStyle = '#8b93a3';
        ctx.beginPath(); ctx.moveTo(lx, ly); ctx.lineTo(rx, ry); ctx.stroke();
        ctx.fillStyle = '#8b93a3';
        const [tx, ty] = c.line.dir === 'L' ? [rx + 6, ry + 4] : [lx - 6 - ctx.measureText(label).width, ly + 4];
        ctx.fillText(label, tx, ty);
      }
      ctx.setLineDash([]);
    }
    racing?.drawRoad(ctx, S); // the game's ideal line (#204), under both laps
    const from = idx(c.ref.minSpeedAt - viewR * 1.2), to = idx(c.ref.minSpeedAt + viewR * 1.2);
    ctx.lineCap = ctx.lineJoin = 'round';
    for (const [r, color] of [[ra, A], [rb, B]] as const) {
      ctx.strokeStyle = color;
      ctx.lineWidth = 3;
      path(r.x, r.z, from, to);
      ctx.stroke();
    }
    const mark = (r: Resampled, d: number | null, color: string, label: string, ring: boolean) => {
      if (d == null) return;
      const i = idx(d);
      const [px, py] = S(r.x[i], r.z[i]);
      ctx.fillStyle = color;
      ctx.strokeStyle = '#0b0e12';
      ctx.lineWidth = 2;
      ctx.beginPath(); ctx.arc(px, py, ring ? 6 : 4.5, 0, Math.PI * 2); ctx.fill(); ctx.stroke();
      ctx.fillStyle = color;
      ctx.font = '11px system-ui';
      ctx.fillText(label, px + 9, py + 4);
    };
    mark(ra, c.ref.brakeAt, A, 'A brakes', true);
    mark(rb, c.you.brakeAt, B, 'B brakes', true);
    mark(ra, c.ref.minSpeedAt, A, `A min ${Math.round(c.ref.minSpeed)}`, false);
    mark(rb, c.you.minSpeedAt, B, `B min ${Math.round(c.you.minSpeed)}`, false);
    // Scale bar and direction of travel.
    ctx.strokeStyle = '#e6e9ef'; ctx.fillStyle = '#e6e9ef'; ctx.lineWidth = 2;
    ctx.beginPath(); ctx.moveTo(14, H - 16); ctx.lineTo(14 + 10 * k, H - 16); ctx.stroke();
    ctx.font = '11px system-ui';
    ctx.fillText('10 m', 14, H - 22);
    ctx.fillText('↑ direction of travel', W - 130, H - 12);
    if (!edges) ctx.fillText('(track edges unavailable)', 14, 18);
    else if (edges.approx) ctx.fillText(`(road approx. — from ${edges.laps ?? 0} driven lap${edges.laps === 1 ? '' : 's'})`, 14, 18);
  }

  canvas.addEventListener('wheel', (e) => {
    e.preventDefault();
    k *= e.deltaY < 0 ? 1.15 : 1 / 1.15;
    draw();
  }, { passive: false });
  let drag: [number, number] | null = null;
  canvas.addEventListener('mousedown', (e) => { drag = [e.clientX, e.clientY]; });
  window.addEventListener('mouseup', () => { drag = null; });
  canvas.addEventListener('mousemove', (e) => {
    if (!drag) return;
    panX += e.clientX - drag[0];
    panY += e.clientY - drag[1];
    drag = [e.clientX, e.clientY];
    draw();
  });
  canvas.addEventListener('click', (e) => e.stopPropagation()); // don't trigger the card's chart zoom
  const btn = (t: string, f: () => void) => {
    const b = document.createElement('button');
    b.className = 'mini';
    b.textContent = t;
    b.onclick = (e) => { e.stopPropagation(); f(); draw(); };
    return b;
  };
  const tools = document.createElement('div');
  tools.className = 'cview-tools';
  tools.append(
    btn('−', () => { k /= 1.3; }),
    btn('+', () => { k *= 1.3; }),
    btn('reset', () => { k = 96 / roadW; panX = 0; panY = H * 0.08; }),
  );
  wrap.append(canvas, tools);
  racing?.onChange(draw);
  draw();
  return wrap;
}

/**
 * A road-scale view that follows a point on the lap: centred on lap A's car
 * at grid index i, heading up, both lines and both cars marked, with the
 * speeds and delta at that point. Wheel zooms.
 */
export interface FollowView {
  /** Hover: both cars at grid index i (the same distance), or null to clear. */
  set(i: number | null): void;
  /** Replay: car A and car B at fractional grid indices on one clock (lap A's time, ms). */
  cars(a: number, b: number, timeMs: number): void;
  /** Markers drawn on the road in world x/z (lock-ups, brake points…), like the track map's. */
  overlay(fn: (ctx: CanvasRenderingContext2D, project: (x: number, z: number) => [number, number]) => void): void;
  /** Draw again (an overlay's data arrived). */
  redraw(): void;
}

/** Value of `v` at fractional index `f` (linear, clamped). */
function atF(v: number[], f: number): number {
  const n = v.length - 1;
  const c = Math.min(n, Math.max(0, f));
  const lo = Math.floor(c), hi = Math.min(n, lo + 1);
  return v[lo] + (v[hi] - v[lo]) * (c - lo);
}

export function followView(
  host: HTMLElement, ra: Resampled, rb: Resampled, deltaS: number[], edges: TrackEdges | null,
  /** Drawn on the road under both laps (the game's ideal line, #204). */
  under?: (ctx: CanvasRenderingContext2D, project: (x: number, z: number) => [number, number]) => void,
): FollowView {
  const canvas = document.createElement('canvas');
  canvas.className = 'follow-view';
  const info = document.createElement('div');
  info.className = 'follow-info';
  host.append(canvas, info);
  const ctx = canvas.getContext('2d')!;
  let k = 9; // px per metre; reset to "road ≈ 96 px" on first draw when edges exist
  let kSet = false;
  let current: number | null = null;
  // Replay positions (fractional indices); null while following the hover cursor.
  let replay: { a: number; b: number; timeMs: number } | null = null;
  let frame = 0;
  // Markers shared with the track map (lock-ups, brake points…), drawn in world x/z.
  let overlay: ((ctx: CanvasRenderingContext2D, project: (x: number, z: number) => [number, number]) => void) | null = null;

  const nearestEdge = (x: number, z: number) => {
    if (!edges) return -1;
    let best = -1, bestD = Infinity;
    for (let j = 0; j < edges.center.length; j += 2) {
      const d = (edges.center[j][0] - x) ** 2 + (edges.center[j][1] - z) ** 2;
      if (d < bestD) { bestD = d; best = j; }
    }
    return best;
  };

  function draw() {
    frame = 0;
    const dpr = window.devicePixelRatio || 1;
    const W = host.clientWidth, H = Math.round(W * 0.75);
    if (canvas.width !== Math.round(W * dpr) || canvas.height !== Math.round(H * dpr)) {
      canvas.width = Math.round(W * dpr);
      canvas.height = Math.round(H * dpr);
      canvas.style.width = `${W}px`;
      canvas.style.height = `${H}px`;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = '#0b0e12';
    ctx.fillRect(0, 0, W, H);
    const i = replay ? replay.a : current;
    const ib = replay ? replay.b : current;
    if (i == null || ib == null) {
      ctx.fillStyle = '#8b93a3';
      ctx.font = '13px system-ui';
      ctx.fillText('Hover the charts or the track map to follow the cars here.', 14, H / 2);
      info.textContent = '';
      return;
    }
    const step = ra.d[1] - ra.d[0] || 2;
    const n = ra.d.length;
    const at = (d: number) => Math.min(n - 1, Math.max(0, Math.round(d / step)));
    const dA = atF(ra.d, i);
    const h0 = at(dA - 6), h1 = at(dA + 6);
    const rot = -Math.PI / 2 - Math.atan2(ra.z[h1] - ra.z[h0], ra.x[h1] - ra.x[h0]);
    const cos = Math.cos(rot), sin = Math.sin(rot);
    const cx = atF(ra.x, i), cz = atF(ra.z, i);
    if (!kSet && edges) {
      const e = nearestEdge(cx, cz);
      if (e >= 0) k = 96 / (Math.hypot(edges.left[e][0] - edges.right[e][0], edges.left[e][1] - edges.right[e][1]) || 10);
      kSet = true;
    }
    const S = (x: number, z: number): [number, number] => {
      const dx = x - cx, dz = z - cz;
      return [W / 2 + (cos * dx - sin * dz) * k, H * 0.6 + (sin * dx + cos * dz) * k];
    };
    const viewR = Math.hypot(W, H) / k;
    if (edges) {
      const near = (p: [number, number]) => Math.hypot(p[0] - cx, p[1] - cz) < viewR * 1.3;
      ctx.fillStyle = '#2a2f38';
      for (let j = 1; j < edges.left.length; j++) {
        if (!near(edges.center[j])) continue;
        const q = [S(...edges.left[j - 1]), S(...edges.left[j]), S(...edges.right[j]), S(...edges.right[j - 1])];
        ctx.beginPath(); ctx.moveTo(...q[0]); ctx.lineTo(...q[1]); ctx.lineTo(...q[2]); ctx.lineTo(...q[3]); ctx.closePath(); ctx.fill();
      }
      ctx.strokeStyle = '#c9ced6'; ctx.lineWidth = 1.5;
      for (const side of [edges.left, edges.right]) {
        ctx.beginPath();
        let open = false;
        side.forEach((p, j) => {
          if (!near(edges.center[j])) { open = false; return; }
          const [px, py] = S(...p);
          if (open) ctx.lineTo(px, py); else { ctx.moveTo(px, py); open = true; }
        });
        ctx.stroke();
      }
    }
    under?.(ctx, S);
    const from = at(dA - viewR), to = at(dA + viewR);
    ctx.lineCap = ctx.lineJoin = 'round';
    for (const [r, color] of [[ra, A], [rb, B]] as const) {
      ctx.strokeStyle = color; ctx.lineWidth = 3; ctx.beginPath();
      for (let j = from; j <= to; j++) { const [px, py] = S(r.x[j], r.z[j]); if (j === from) ctx.moveTo(px, py); else ctx.lineTo(px, py); }
      ctx.stroke();
    }
    if (overlay) {
      ctx.save();
      overlay(ctx, S);
      ctx.restore();
    }
    // Both cars: at this distance along the lap (hover), or at this moment (replay).
    for (const [r, f, color] of [[rb, ib, B], [ra, i, A]] as const) {
      const [px, py] = S(atF(r.x, f), atF(r.z, f));
      ctx.fillStyle = color; ctx.strokeStyle = '#0b0e12'; ctx.lineWidth = 2;
      ctx.beginPath(); ctx.arc(px, py, 7, 0, Math.PI * 2); ctx.fill(); ctx.stroke();
    }
    ctx.fillStyle = '#e6e9ef'; ctx.font = '11px system-ui';
    ctx.strokeStyle = '#e6e9ef'; ctx.lineWidth = 2;
    ctx.beginPath(); ctx.moveTo(12, H - 12); ctx.lineTo(12 + 10 * k, H - 12); ctx.stroke();
    ctx.fillText('10 m', 12, H - 18);
    ctx.fillText('↑ direction of travel', W - 122, H - 10);
    if (replay) {
      // Time gap = B's time minus A's at A's spot; distance gap along the lap.
      const d = atF(deltaS, i);
      const m = dA - atF(rb.d, ib);
      const sec = replay.timeMs / 1000;
      const clock = `${Math.floor(sec / 60)}:${(sec % 60).toFixed(1).padStart(4, '0')}`;
      info.innerHTML = `<b>${clock}</b> · ${(dA / 1000).toFixed(2)} km · <span style="color:${A}">A ${Math.round(atF(ra.speed, i))} km/h · gear ${Math.round(ra.gear[Math.round(i)])}</span> · <span style="color:${B}">B ${Math.round(atF(rb.speed, ib))} km/h · gear ${Math.round(rb.gear[Math.round(ib)])}</span> · <span class="${d > 0 ? 'slower' : 'faster'}">B ${Math.abs(d).toFixed(2)} s, ${Math.abs(m).toFixed(0)} m ${d > 0 ? 'behind' : 'ahead'}</span>`;
      return;
    }
    const gap = Math.hypot(ra.x[i] - rb.x[i], ra.z[i] - rb.z[i]);
    const d = deltaS[i];
    info.innerHTML = `<b>${(ra.d[i] / 1000).toFixed(2)} km</b> · <span style="color:${A}">A ${Math.round(ra.speed[i])} km/h · gear ${Math.round(ra.gear[i])}</span> · <span style="color:${B}">B ${Math.round(rb.speed[i])} km/h · gear ${Math.round(rb.gear[i])}</span> · lines ${gap.toFixed(1)} m apart · <span class="${d > 0 ? 'slower' : 'faster'}">B ${d > 0 ? '+' : '−'}${Math.abs(d).toFixed(2)} s</span>`;
  }

  canvas.addEventListener('wheel', (e) => { e.preventDefault(); k *= e.deltaY < 0 ? 1.15 : 1 / 1.15; kSet = true; if (!frame) frame = requestAnimationFrame(draw); }, { passive: false });
  draw();
  return {
    set(i) {
      if (i === current && !replay) return;
      current = i;
      replay = null;
      if (!frame) frame = requestAnimationFrame(draw);
    },
    cars(a, b, timeMs) {
      replay = { a, b, timeMs };
      if (!frame) frame = requestAnimationFrame(draw);
    },
    overlay(fn) {
      overlay = fn;
      if (!frame) frame = requestAnimationFrame(draw);
    },
    redraw() {
      if (!frame) frame = requestAnimationFrame(draw);
    },
  };
}
