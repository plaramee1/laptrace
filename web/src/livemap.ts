// The live track map (#9): the track's outline with a dot per car, from /api/live.
// On the dashboard and on the RL driver page (where it follows the policy's car).
import { drawStageEnds, isRally } from './rallymap'; // AC Rally: stage ends
import { LiveOutline, type MapSnap } from './mapref'; // outline follows the current combo

/** The parts of a /api/live snapshot the map reads. */
export interface MapLive extends MapSnap {
  graphics: { coords: [number, number, number]; status: number } | null;
  cars: {
    player: number;
    session_type: number;
    cars: Array<{ index: number; x: number; z: number; in_pitlane: boolean; race_position: number }>;
  } | null;
}

/** Live track map: outline from the personal-best lap (or the player's own path
 *  as it is driven), with a dot per car. AC world: x right, +z down the screen. */
export function liveMap(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext('2d')!;
  const ol = new LiveOutline(); // drops the outline on a new combo or a null reference

  function update(s: MapLive) {
    const me = s.cars?.cars.find((c) => c.index === s.cars!.player);
    const g = s.graphics;
    const pos: [number, number] | null = me ? [me.x, me.z] : g && g.status === 2 ? [g.coords[0], g.coords[2]] : null;
    ol.update(s, pos);
    draw(s);
  }

  function draw(s: MapLive) {
    const dpr = window.devicePixelRatio || 1;
    const w = canvas.clientWidth, h = canvas.clientHeight;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    const line = ol.line();
    const cars = s.cars?.cars ?? [];
    const pts = line.length > 1 ? line : cars.map((c) => [c.x, c.z] as [number, number]);
    if (pts.length === 0) return;
    let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
    for (const [x, y] of pts) { minX = Math.min(minX, x); maxX = Math.max(maxX, x); minY = Math.min(minY, y); maxY = Math.max(maxY, y); }
    const pad = 18;
    const k = Math.min((w - 2 * pad) / (maxX - minX || 1), (h - 2 * pad) / (maxY - minY || 1));
    const ox = (w - (maxX - minX) * k) / 2, oy = (h - (maxY - minY) * k) / 2;
    const P = (x: number, y: number): [number, number] => [ox + (x - minX) * k, oy + (y - minY) * k];
    if (line.length > 1) {
      ctx.strokeStyle = '#2b3340';
      ctx.lineWidth = 9;
      ctx.lineJoin = ctx.lineCap = 'round';
      ctx.beginPath();
      line.forEach(([x, y], i) => { const [px, py] = P(x, y); if (i) ctx.lineTo(px, py); else ctx.moveTo(px, py); });
      ctx.stroke();
      if (isRally(s)) drawStageEnds(ctx, line, P);
    }
    const me = s.cars?.player ?? 0;
    cars.forEach((c, i) => {
      if (c.index === me) return;
      const [px, py] = P(c.x, c.z);
      ctx.fillStyle = c.in_pitlane ? '#5a6270' : '#d7dce4';
      ctx.beginPath(); ctx.arc(px, py, 6, 0, Math.PI * 2); ctx.fill();
      ctx.fillStyle = '#0e1116';
      ctx.font = 'bold 8px system-ui';
      ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
      ctx.fillText(String(s.cars!.session_type === 3 && c.race_position > 0 ? c.race_position : i + 1), px, py + 0.5);
    });
    const mine = cars.find((c) => c.index === me);
    const g = s.graphics;
    // Without the CSP app there are no other cars, but the player's own position still comes from AC.
    const myPos: [number, number] | null = mine ? [mine.x, mine.z] : g && g.status === 2 ? [g.coords[0], g.coords[2]] : null;
    if (myPos) {
      const [px, py] = P(myPos[0], myPos[1]);
      ctx.fillStyle = '#4c9aff'; ctx.strokeStyle = '#ffffff'; ctx.lineWidth = 2;
      ctx.beginPath(); ctx.arc(px, py, 8, 0, Math.PI * 2); ctx.fill(); ctx.stroke();
    }
  }

  return { update, destroy() { /* nothing global to undo */ } };
}

/** A card with the live map that keeps itself up to date over /ws/live; stop() closes it. */
export function mountLiveMap(title = 'Track'): { el: HTMLElement; stop(): void } {
  const el = document.createElement('div');
  el.className = 'mld-card livemap-card';
  const h = document.createElement('h2');
  h.className = 'mld-h';
  h.textContent = title;
  const canvas = document.createElement('canvas');
  canvas.className = 'livemap';
  canvas.style.cssText = 'display:block;width:100%;height:340px';
  const note = document.createElement('p');
  note.className = 'mld-note muted';
  note.textContent = 'Waiting for the game…';
  el.append(h, canvas, note);
  const map = liveMap(canvas);
  let ws: WebSocket | null = null;
  let closed = false;
  const connect = () => {
    if (closed) return;
    ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/live`);
    ws.onmessage = (e) => {
      const s = JSON.parse(e.data) as MapLive & { connected?: boolean };
      note.textContent = s.connected ? '' : 'No game sending.';
      map.update(s);
    };
    ws.onclose = () => { if (!closed) setTimeout(connect, 1000); };
  };
  connect();
  return { el, stop() { closed = true; ws?.close(); map.destroy(); } };
}
