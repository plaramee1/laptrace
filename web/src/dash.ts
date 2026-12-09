// Full-screen live dashboard (#/dash): gear, RPM bar with shift light, speed,
// live delta to the personal best, predicted lap, timing and fuel.

import { fmtDelta, fmtLap } from './api';
import { LiveCoach } from './livecoach';
import { mountPlanLine } from './plan';
import { mountTrackBriefLine } from './trackbrief'; // #345
import { mountDrillHud } from './drillhud'; // #307 live drill mode
import { mountFuelAdd, trendView, type GapTrend } from './racetools'; // #14
import { mountIdleScreen } from './idlescreen';
import { liveMap } from './livemap'; // track outline + cars (shared with the RL driver page)
import './dashfit.css'; // lap times fit their tiles (#279 follow-up)
import { mountRallyStrip, withRallyDelta } from './rallylive'; // AC Rally: stage delta, splits, distance to go

interface Live {
  game: string | null;
  connected: boolean;
  gear: string | null;
  physics: { speed_kmh: number; rpm: number; gas: number; brake: number; clutch: number; fuel: number; tyre_psi: number[]; tyre_core_c: number[] } | null;
  incar: import('./setup').InCar | null;
  graphics: {
    coords: [number, number, number];
    status: number; current_ms: number; last_ms: number; best_ms: number; completed_laps: number;
    sector_index: number; last_sector_ms: number; is_in_pit: number; norm_pos: number;
  } | null;
  statics: { max_rpm: number; max_fuel: number; sector_count: number; car: string; track: string; track_config?: string; track_length_m: number } | null;
  delta_ms: number | null;
  ref_lap_ms: number | null;
  ref_lap_id: number | null;
  predicted_ms: number | null;
  ideal_ms?: number | null;
  gap_trend?: GapTrend | null;
  cars: {
    focused: number;
    player: number;
    track_length_m: number;
    session_type: number;
    cars: Array<{
      index: number; name: string; x: number; z: number; spline: number; speed_kmh: number;
      lap_time_ms: number; last_lap_ms: number; best_lap_ms: number; lap_count: number;
      race_position: number; in_pitlane: boolean; ai: boolean; gap_ahead_s: number | null;
    }>;
  } | null;
}

const SEGMENTS = 24;

/** "▲ +0.31 s/lap ahead · ▼ −0.12 s/lap behind" for the dash. */
function dashTrend(s: { gap_trend?: GapTrend | null }): string {
  const one = (n: GapTrend['ahead'] | undefined, label: string) => {
    const v = trendView(n);
    return v ? `<span class="${v.cls}">${v.arrow} ${v.text}</span> <small class="muted">${label} ${n!.gap_s.toFixed(1)}s</small>` : `<small class="muted">no car ${label}</small>`;
  };
  return `${one(s.gap_trend?.ahead, 'ahead')}<br>${one(s.gap_trend?.behind, 'behind')}`;
}

export function showDash(app: HTMLElement): () => void {
  document.body.classList.add('dash-mode');
  const seg = Array.from({ length: SEGMENTS }, () => {
    const s = document.createElement('div');
    s.className = 'seg';
    return s;
  });
  app.innerHTML = `
    <div class="dash-wrap">
    <div class="dash">
      <div class="rpm">${''}</div>
      <div class="mid">
        <div class="cell left"><div class="lbl">km/h</div><div class="val xl" id="d-speed">–</div>
          <div class="pedals"><div class="pedal clutch"><div id="d-clutch"></div></div><div class="pedal brake"><div id="d-brake"></div></div><div class="pedal"><div id="d-gas"></div></div></div></div>
        <div class="cell center"><div class="gear" id="d-gear">–</div><div class="lbl" id="d-rpm">– rpm</div></div>
        <div class="cell right"><div class="lbl">vs best</div><div class="val xl" id="d-delta">–</div>
          <div class="lbl">predicted <span id="d-pred">–</span></div>
          <div class="lbl">ideal <span id="d-ideal">–</span></div></div>
      </div>
      <div class="carrow">
        <div class="cell"><div class="lbl">Brake bias</div><div class="val" id="d-bb">–</div></div>
        <div class="cell"><div class="lbl">TC</div><div class="val" id="d-tc">–</div></div>
        <div class="cell"><div class="lbl">ABS</div><div class="val" id="d-abs">–</div></div>
        <div class="cell"><div class="lbl">Engine brake</div><div class="val" id="d-eb">–</div></div>
        <div class="cell tyres"><div class="lbl">Tyres psi · °C</div><div class="tyre-grid" id="d-tyres"></div></div>
      </div>
      <div class="bottom">
        <div class="cell"><div class="lbl">Lap</div><div class="val" id="d-cur">–</div></div>
        <div class="cell"><div class="lbl">Last</div><div class="val" id="d-last">–</div></div>
        <div class="cell"><div class="lbl">Best</div><div class="val" id="d-best">–</div></div>
        <div class="cell"><div class="lbl">Sector</div><div class="val" id="d-sector">–</div><div class="lbl" id="d-lastsec"></div></div>
        <div class="cell"><div class="lbl">Laps</div><div class="val" id="d-laps">–</div></div>
        <div class="cell"><div class="lbl">Fuel</div><div class="val" id="d-fuel">–</div></div>
      </div>
      <div class="racerow"><div class="cell" id="d-fueladd"></div><div class="cell"><div class="lbl">Gap trend</div><div id="d-trend" class="dash-trend">–</div></div></div>
      <div class="status" id="d-status">connecting…</div>
    </div>
    <aside class="side">
      <canvas id="d-map"></canvas>
      <table class="timing"><thead><tr><th>P</th><th>Driver</th><th>Best</th><th>Last</th><th>Gap</th></tr></thead><tbody id="d-timing"></tbody></table>
      <div class="lbl side-note" id="d-cars-note"></div>
    </aside>
    </div>`;
  app.querySelector('.rpm')!.append(...seg);
  const $ = (id: string) => app.querySelector<HTMLElement>('#' + id)!;
  const dash = app.querySelector<HTMLElement>('.dash')!;
  dash.addEventListener('dblclick', () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void document.documentElement.requestFullscreen();
  });

  const map = liveMap(app.querySelector<HTMLCanvasElement>('#d-map')!);
  const coach = new LiveCoach(dash, 'dash');
  const leavePlan = mountPlanLine(app.querySelector<HTMLElement>('.side')!, 'dash-plan');
  const leaveBrief = mountTrackBriefLine(app.querySelector<HTMLElement>('.side')!);
  const leaveDrill = mountDrillHud(app.querySelector<HTMLElement>('.side')!, 'dash');
  const idle = mountIdleScreen(); // driver name and number while no game runs
  const rallyStrip = mountRallyStrip(app.querySelector<HTMLElement>('.side')!, 'dash', 4); // under the map: rally has no timing table
  let ws: WebSocket | null = null;
  let closed = false;
  let lastSector = { index: -1, ms: 0 };

  function render(s: Live) {
    s = withRallyDelta(s); rallyStrip.update(s);
    map.update(s);
    idle.update(s.connected);
    coach.update(s);
    renderTiming(s);
    $('d-status').textContent = s.connected ? '' : s.game ? 'no telemetry — is the game running?' : 'waiting for the game…';
    const p = s.physics, g = s.graphics, st = s.statics;
    if (!p || !g) return;
    $('d-speed').textContent = p.speed_kmh.toFixed(0);
    $('d-gear').textContent = s.gear ?? '–';
    $('d-rpm').textContent = `${p.rpm} rpm`;
    $('d-gas').style.height = `${(p.gas * 100).toFixed(0)}%`;
    $('d-brake').style.height = `${(p.brake * 100).toFixed(0)}%`;
    // AC reports clutch engagement (1 = pedal up); the bar shows how far the pedal is pressed.
    $('d-clutch').style.height = `${((1 - (p.clutch ?? 1)) * 100).toFixed(0)}%`;

    const ic = s.incar;
    const lvl = (v: number, n: number) => (n > 0 ? `${v}` : '–');
    $('d-bb').textContent = ic && ic.brake_bias > 0 ? `${(ic.brake_bias * 100).toFixed(1)}%` : '–';
    $('d-tc').textContent = ic ? lvl(ic.tc, ic.tc_modes) : '–';
    $('d-abs').textContent = ic ? lvl(ic.abs, ic.abs_modes) : '–';
    $('d-eb').textContent = ic ? lvl(ic.engine_brake, ic.engine_brake_count) : '–';
    const tyres = $('d-tyres');
    if (p.tyre_psi && tyres.childElementCount !== 4) {
      tyres.replaceChildren(...[0, 1, 2, 3].map(() => { const d = document.createElement('div'); d.className = 'tyre'; return d; }));
    }
    p.tyre_psi?.forEach((psi, i) => {
      const t = p.tyre_core_c[i];
      const e = tyres.children[i] as HTMLElement;
      e.textContent = `${psi.toFixed(1)} · ${t.toFixed(0)}°`;
      e.className = 'tyre ' + (t < 65 ? 'cold' : t > 105 ? 'hot' : 'ok');
    });

    const max = st?.max_rpm || 8000;
    const frac = Math.min(1, p.rpm / max);
    const lit = Math.round(frac * SEGMENTS);
    const shift = frac >= 0.95;
    dash.classList.toggle('shift', shift);
    seg.forEach((e, i) => {
      e.className = 'seg' + (i < lit ? (i < SEGMENTS * 0.6 ? ' g' : i < SEGMENTS * 0.85 ? ' y' : ' r') : '');
    });

    const live = g.status === 2;
    $('d-cur').textContent = live ? fmtLap(g.current_ms) : '–';
    $('d-last').textContent = g.last_ms > 0 ? fmtLap(g.last_ms) : '–';
    const best = s.ref_lap_ms ?? (g.best_ms > 0 ? g.best_ms : null);
    $('d-best').textContent = best ? fmtLap(best) : '–';
    $('d-laps').textContent = String(g.completed_laps);
    $('d-ideal').textContent = [s.gap_trend?.session_ideal_ms, s.ideal_ms].map((v) => (v ? fmtLap(v) : '–')).join(' · ');
    $('d-trend').innerHTML = dashTrend(s);
    $('d-fuel').textContent = st?.max_fuel ? `${p.fuel.toFixed(1)} L` : `${p.fuel.toFixed(1)}`;

    if (g.sector_index !== lastSector.index) {
      if (lastSector.index >= 0) lastSector.ms = g.last_sector_ms;
      lastSector.index = g.sector_index;
    }
    $('d-sector').textContent = `S${g.sector_index + 1}`;
    $('d-lastsec').textContent = lastSector.ms ? `prev ${(lastSector.ms / 1000).toFixed(3)}` : '';

    const d = $('d-delta');
    if (s.delta_ms != null && live) {
      d.textContent = fmtDelta(s.delta_ms);
      d.className = 'val xl ' + (s.delta_ms > 0 ? 'slower' : 'faster');
      $('d-pred').textContent = s.predicted_ms ? fmtLap(s.predicted_ms) : '–';
    } else {
      d.textContent = s.ref_lap_ms ? '–' : 'no best yet';
      d.className = 'val xl muted';
      $('d-pred').textContent = '–';
    }
  }

  function renderTiming(s: Live) {
    const tbody = $('d-timing');
    const note = $('d-cars-note');
    if (!s.cars) {
      tbody.replaceChildren();
      note.textContent = s.connected ? 'Other cars need the laptrace CSP app (apps/lua/laptrace).' : '';
      return;
    }
    note.textContent = '';
    const me = s.cars.player;
    tbody.replaceChildren(...s.cars.cars.slice(0, 24).map((c, i) => {
      const tr = document.createElement('tr');
      if (c.index === me) tr.className = 'me';
      const cells = [
        String(s.cars!.session_type === 3 && c.race_position > 0 ? c.race_position : i + 1),
        c.name + (c.in_pitlane ? ' · PIT' : ''),
        c.best_lap_ms > 0 ? fmtLap(c.best_lap_ms) : '–',
        c.last_lap_ms > 0 ? fmtLap(c.last_lap_ms) : '–',
        i === 0 ? '' : c.gap_ahead_s != null ? `+${c.gap_ahead_s.toFixed(c.gap_ahead_s < 10 ? 2 : 1)}` : '–',
      ];
      for (const v of cells) {
        const td = document.createElement('td');
        td.textContent = v;
        tr.append(td);
      }
      return tr;
    }));
  }

  function connect() {
    if (closed) return;
    ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/live`);
    ws.onmessage = (e) => render(JSON.parse(e.data) as Live);
    ws.onclose = () => {
      $('d-status').textContent = 'server unreachable — retrying';
      setTimeout(connect, 1000);
    };
  }
  connect();
  const leaveFuelAdd = mountFuelAdd($('d-fueladd'));

  return () => {
    closed = true;
    rallyStrip.destroy();
    leaveFuelAdd();
    map.destroy();
    coach.destroy();
    leavePlan(); leaveBrief();
    leaveDrill();
    idle.destroy();
    ws?.close();
    document.body.classList.remove('dash-mode');
  };
}

