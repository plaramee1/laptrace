// Track map: lap A's line, coloured by where B gains (green) or loses (red)
// time, with a marker that follows the chart cursor.

import type { Resampled } from './compare';

/** Seconds per 100 m at which the colour saturates. */
const SATURATE = 0.15;

export function rateColor(rate: number): string {
  const f = Math.max(-1, Math.min(1, rate / SATURATE));
  const grey = [120, 128, 140];
  const tgt = f > 0 ? [255, 92, 92] : [76, 195, 138];
  const k = Math.abs(f);
  const c = grey.map((g, i) => Math.round(g + (tgt[i] - g) * k));
  return `rgb(${c[0]},${c[1]},${c[2]})`;
}

export interface TrackMap {
  /** Move the marker to grid index `i` (or hide it with null). */
  mark(i: number | null): void;
  /** Replay: car A and car B at fractional grid indices (null = back to the hover marker). */
  cars(a: number | null, b?: number): void;
  /** Draw the overlay again (its markers changed). */
  redraw(): void;
  destroy(): void;
}

export function drawTrackMap(
  host: HTMLElement,
  a: Resampled,
  rate: number[],
  onHover: (i: number | null) => void,
  /** Lap B's line, for placing car B during a replay (defaults to lap A's line). */
  b?: Resampled,
  /** Drawn over the line once per size; `project` maps world x/z to the canvas (lock-ups, #52). */
  overlay?: (ctx: CanvasRenderingContext2D, project: (x: number, z: number) => [number, number]) => void,
): TrackMap {
  const canvas = document.createElement('canvas');
  canvas.className = 'trackmap';
  host.append(canvas);
  const ctx = canvas.getContext('2d')!;
  // Top view. AC's world is left-handed (DirectX): with x to the right, +z must
  // point down the screen or the map comes out mirrored (checked on Lime Rock,
  // which runs clockwise with Big Bend a right-hander).
  const xs = a.x;
  const ys = a.z;
  const minX = Math.min(...xs), maxX = Math.max(...xs);
  const minY = Math.min(...ys), maxY = Math.max(...ys);
  let marker: number | null = null;
  let carA: number | null = null;
  let carB: number | null = null;
  let scale = 1, ox = 0, oy = 0;
  // The coloured line is costly to stroke; draw it once per size into here.
  const base = document.createElement('canvas');
  let baseKey = '';

  const toScreen = (i: number): [number, number] => [ox + (xs[i] - minX) * scale, oy + (ys[i] - minY) * scale];
  /** Screen point at a fractional grid index, on `line` (default lap A). */
  const toScreenF = (f: number, line: Resampled = a): [number, number] => {
    const n = line.x.length - 1;
    const c = Math.min(n, Math.max(0, f));
    const lo = Math.floor(c), hi = Math.min(n, lo + 1), k = c - lo;
    const x = line.x[lo] + (line.x[hi] - line.x[lo]) * k;
    const y = line.z[lo] + (line.z[hi] - line.z[lo]) * k;
    return [ox + (x - minX) * scale, oy + (y - minY) * scale];
  };

  function dot(p: [number, number], fill: string, r: number) {
    ctx.fillStyle = fill;
    ctx.strokeStyle = '#0e1116';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.arc(p[0], p[1], r, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
  }

  function render() {
    const dpr = window.devicePixelRatio || 1;
    const w = host.clientWidth;
    const h = Math.max(220, Math.min(420, w * 0.75));
    canvas.style.width = `${w}px`;
    canvas.style.height = `${h}px`;
    if (canvas.width !== Math.round(w * dpr)) canvas.width = Math.round(w * dpr);
    if (canvas.height !== Math.round(h * dpr)) canvas.height = Math.round(h * dpr);
    const pad = 16;
    scale = Math.min((w - 2 * pad) / (maxX - minX || 1), (h - 2 * pad) / (maxY - minY || 1));
    ox = (w - (maxX - minX) * scale) / 2;
    oy = (h - (maxY - minY) * scale) / 2;
    const key = `${w}x${h}@${dpr}`;
    if (key !== baseKey) {
      baseKey = key;
      base.width = canvas.width;
      base.height = canvas.height;
      drawBase(base.getContext('2d')!, dpr, w, h);
    }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(base, 0, 0);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (carA != null && carB != null) {
      // Draw B first so A stays visible when the cars overlap.
      dot(toScreenF(carB, b ?? a), '#ff8b3d', 6);
      dot(toScreenF(carA), '#4c9aff', 6);
    } else if (marker != null) {
      dot(toScreen(marker), '#ffffff', 6);
    }
  }

  function drawBase(ctx: CanvasRenderingContext2D, dpr: number, w: number, h: number) {
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    // Wide dark underlay so the coloured line reads as a road.
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.strokeStyle = '#232a35';
    ctx.lineWidth = 11;
    ctx.beginPath();
    for (let i = 0; i < xs.length; i++) {
      const [px, py] = toScreen(i);
      if (i === 0) ctx.moveTo(px, py);
      else ctx.lineTo(px, py);
    }
    ctx.stroke();
    ctx.lineWidth = 5;
    for (let i = 1; i < xs.length; i++) {
      const [x0, y0] = toScreen(i - 1);
      const [x1, y1] = toScreen(i);
      ctx.strokeStyle = rateColor(rate[i]);
      ctx.beginPath();
      ctx.moveTo(x0, y0);
      ctx.lineTo(x1, y1);
      ctx.stroke();
    }
    // Start/finish line.
    const [sx, sy] = toScreen(0);
    ctx.fillStyle = '#e6e9ef';
    ctx.fillRect(sx - 3, sy - 3, 6, 6);
    overlay?.(ctx, (x, z) => [ox + (x - minX) * scale, oy + (z - minY) * scale]);
  }

  function nearest(px: number, py: number): number | null {
    let best = -1;
    let bestD = Infinity;
    for (let i = 0; i < xs.length; i += 2) {
      const [x, y] = toScreen(i);
      const d = (x - px) ** 2 + (y - py) ** 2;
      if (d < bestD) { bestD = d; best = i; }
    }
    return bestD < 30 ** 2 ? best : null;
  }

  canvas.addEventListener('mousemove', (e) => {
    const r = canvas.getBoundingClientRect();
    onHover(nearest(e.clientX - r.left, e.clientY - r.top));
  });
  canvas.addEventListener('mouseleave', () => onHover(null));
  const onResize = () => render();
  window.addEventListener('resize', onResize);
  render();

  return {
    mark(i) {
      if (i === marker && carA == null) return;
      marker = i;
      carA = carB = null;
      render();
    },
    cars(ia, ib) {
      carA = ia;
      carB = ia == null ? null : ib ?? ia;
      render();
    },
    redraw() {
      baseKey = '';
      render();
    },
    destroy() {
      window.removeEventListener('resize', onResize);
      canvas.remove();
    },
  };
}
