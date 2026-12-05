// "Pit wall" (#/pitwall): a dense race dashboard — leaderboard, track map,
// track relatives, lap times, sectors, assists, fuel, telemetry traces,
// tyres, damage and tyre-pressure history.

import { fmtLap } from './api';
import { LiveCoach } from './livecoach';
import { mountEngineer } from './engineer';
import { mountRecording } from './recording';
import { mountGoals } from './goals';
import { mountPlan } from './plan';
import { mountCornerCoach } from './cornercoach';
import { mountDrillHud } from './drillhud'; // #307 live drill mode
import { mountSpokenDebrief } from './spokendebrief';
import { mountAwake } from './awake';
import { brakeColor, brakeFill, brakeState } from './brakes';
import { fitBrakes } from './brakefit'; // #279
import { psiSetLine, watchLivePressure } from './pressure';
import { rivalHtml } from './rival';
import { mountStrategy } from './strategy';
import { mountNoTelemetry } from './bridgecheck'; // game running, no telemetry
import { mountPitwallIdle } from './pitwallidle'; // idle screen when no game runs
import { trendChip, idealHtml, mountFuelAdd, type GapTrend } from './racetools'; // #14
import { drawStageEnds, isRally, rallyDamageHtml, stageLine } from './rallymap'; // AC Rally: stage ends, no damage

interface Car {
  index: number; name: string; x: number; z: number; spline: number; speed_kmh: number;
  lap_time_ms: number; last_lap_ms: number; best_lap_ms: number; lap_count: number; race_position: number;
  estimated_lap_ms: number; in_pitlane: boolean; ai: boolean; gap_ahead_s: number | null; gap_leader_s: number | null;
  last_splits: number[]; best_splits: number[]; current_splits: number[]; current_sector: number;
  start_position: number; pit_stops: number;
}
interface Live {
  game?: string | null;
  connected: boolean;
  gear: string | null;
  physics: {
    speed_kmh: number; rpm: number; gas: number; brake: number; clutch: number; fuel: number;
    tyre_psi: number[]; tyre_core_c: number[]; tyre_wear: number[]; brake_temp_c: number[];
    tyre_temp_i: number[]; tyre_temp_m: number[]; tyre_temp_o: number[]; car_damage: number[];
  } | null;
  graphics: { status: number; current_ms: number; last_ms: number; best_ms: number; completed_laps: number; session_time_left_ms: number; number_of_laps: number; coords: number[]; norm_pos: number; sector_index: number } | null;
  statics: { track: string; car: string; max_rpm: number; max_fuel: number; track_length_m: number } | null;
  incar: { brake_bias: number; tc: number; abs: number; engine_brake: number; fuel_map: number; fuel_per_lap: number; tc_modes: number; abs_modes: number; engine_brake_count: number; damage: number[] } | null;
  not_recording?: string | null;
  gap_trend?: GapTrend | null; ideal_ms?: number | null;
  delta_ms: number | null; predicted_ms: number | null; ref_lap_ms: number | null; ref_lap_id: number | null;
  cars: { player: number; session_type: number; session_time_left_ms: number; overall_best_ms: number; overall_best_splits: number[]; cars: Car[] } | null;
}

const SESSION = ['—', 'Practice', 'Qualify', 'Race', 'Hotlap', 'Time attack', 'Drift', 'Drag'];
const WHEELS = ['FL', 'FR', 'RL', 'RR'];

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);
const t = (ms: number) => (ms > 0 ? fmtLap(ms) : '–');
const sec = (ms: number) => (ms > 0 ? (ms / 1000).toFixed(3) : '–');
const clock = (ms: number) => {
  if (!(ms > 0)) return '–';
  const s = Math.floor(ms / 1000);
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  return h ? `${h}:${String(m).padStart(2, '0')}:${String(r).padStart(2, '0')}` : `${String(m).padStart(2, '0')}:${String(r).padStart(2, '0')}`;
};
/** purple = overall best, green = this car's best, '' = normal. */
const tone = (v: number, overall: number, own: number) => (v > 0 && overall > 0 && v <= overall ? 'purple' : v > 0 && own > 0 && v <= own ? 'green' : '');

export function showPitwall(app: HTMLElement): () => void {
  document.body.classList.add('dash-mode');
  app.innerHTML = `
  <div class="pw">
    <section class="pw-board">
      <div class="pw-head" id="pw-head"></div>
      <table class="pw-table"><thead><tr>
        <th>P</th><th></th><th>Driver</th><th>Pit</th><th>Lap</th><th>Gap</th><th>Int</th><th>Best</th><th>Last</th><th>S1</th><th>S2</th><th>S3</th>
      </tr></thead><tbody id="pw-rows"></tbody></table>
    </section>
    <section class="pw-map"><div class="pw-title">Track</div><canvas id="pw-map"></canvas><div class="pw-maphead" id="pw-maphead"></div></section>
    <div class="pw-row2"><section class="pw-rel" id="pw-rel"></section><section id="pw-eng"></section></div>
    <div class="pw-bottom">
      <section class="pw-mod"><div class="pw-title">Lap times</div><div id="pw-laps"></div></section>
      <section class="pw-mod"><div class="pw-title">Sectors</div><div id="pw-sectors"></div></section>
      <section class="pw-mod pw-assist"><div class="pw-title">Car</div><div class="pw-tiles" id="pw-tiles"></div><div class="pw-title">Fuel</div><div id="pw-fueladd"></div><div class="pw-fuel" id="pw-fuel"></div><div class="pw-title">Strategy</div><div class="pw-strat" id="pw-strat"></div></section>
      <section class="pw-mod"><div class="pw-title">Telemetry</div><div class="pw-telem"><div class="pw-pedals" id="pw-pedals"></div><div class="pw-traces"><canvas id="pw-speed"></canvas><canvas id="pw-gear"></canvas></div></div></section>
      <section class="pw-mod"><div class="pw-title">Tyres</div><div class="pw-tyres" id="pw-tyres"></div><div class="pw-title pw-brakes-title">Brakes</div><div class="pw-brakes" id="pw-brakes"></div></section>
      <section class="pw-mod"><div class="pw-title">Damage</div><div class="pw-damage" id="pw-damage"></div></section>
      <section class="pw-mod"><div class="pw-title">Tyre pressure history</div><canvas id="pw-psi"></canvas></section>
    </div>
    <div class="pw-status" id="pw-status"></div>
  </div>`;
  const $ = (id: string) => app.querySelector<HTMLElement>('#' + id)!;
  const map = trackMap($('pw-map') as HTMLCanvasElement);
  const coach = new LiveCoach(app.querySelector<HTMLElement>('.pw')!, 'pitwall');
  const leaveEngineer = mountEngineer($('pw-eng'));
  const showRecording = mountRecording(app.querySelector<HTMLElement>('.pw-board')!);
  const leaveGoals = mountGoals(app.querySelector<HTMLElement>('.pw-board')!);
  const leavePlan = mountPlan(app.querySelector<HTMLElement>('.pw-board')!);
  const leaveCornerCoach = mountCornerCoach(app.querySelector<HTMLElement>('.pw-board')!);
  const leaveDrill = mountDrillHud(app.querySelector<HTMLElement>('.pw-board')!, 'pitwall', app.querySelector('.pw-head'));
  const leaveDebrief = mountSpokenDebrief(app.querySelector<HTMLElement>('.pw-board')!);
  const leaveBridge = mountNoTelemetry(app.querySelector<HTMLElement>('.pw-board')!);
  const idle = mountPitwallIdle(app.querySelector<HTMLElement>('.pw-board')!);
  const leaveAwake = mountAwake(app.querySelector<HTMLElement>('.pw-map')!, 'pitwall');
  const stopPressure = watchLivePressure();
  const leaveStrategy = mountStrategy($('pw-strat'));
  const leaveFuelAdd = mountFuelAdd($('pw-fueladd'));
  const speedHist: Array<[number, number, number]> = []; // speed, rpm frac, gear
  const psiHist: number[][] = [[], [], [], []];
  let lastPsi = 0, lastBoard = 0;
  let ws: WebSocket | null = null;
  let closed = false;

  function render(s: Live) {
    idle.update(s.connected);
    $('pw-status').textContent = s.connected ? '' : 'waiting for the game…';
    showRecording(s.not_recording);
    const p = s.physics, g = s.graphics, cars = s.cars, st = s.statics;
    const now = performance.now();
    const me = cars?.cars.find((c) => c.index === cars.player) ?? null;
    if (now - lastBoard > 200) {
      lastBoard = now;
      renderHead(s, me);
      renderBoard(s);
      renderRelative(s, me);
      renderLaps(s, me);
      renderSectors(s, me);
      renderTiles(s);
      renderFuel(s, me);
      renderTyres(s);
      renderBrakes(s);
      renderDamage(s);
    }
    map.update(s);
    coach.update(s);
    if (p) {
      speedHist.push([p.speed_kmh, st?.max_rpm ? p.rpm / st.max_rpm : 0, Number(s.gear) || 0]);
      if (speedHist.length > 300) speedHist.shift();
      renderPedals(p);
      traces();
      if (now - lastPsi > 1000) {
        lastPsi = now;
        p.tyre_psi.forEach((v, i) => { psiHist[i].push(v); if (psiHist[i].length > 300) psiHist[i].shift(); });
        psiChart();
      }
    }
    void g;
  }

  function renderHead(s: Live, me: Car | null) {
    const c = s.cars, g = s.graphics;
    const n = c?.cars.length ?? 0;
    const lap = (me?.lap_count ?? g?.completed_laps ?? 0) + 1;
    const left = c?.session_time_left_ms ?? g?.session_time_left_ms ?? 0;
    const best = me?.best_lap_ms || g?.best_ms || 0;
    const last = me?.last_lap_ms || g?.last_ms || 0;
    const ob = c?.overall_best_ms ?? 0;
    $('pw-head').innerHTML = `
      <div><div class="k">${esc(SESSION[c?.session_type ?? 0] ?? '—')}</div><div class="v">L${lap}${g?.number_of_laps ? '<small>/' + g.number_of_laps + '</small>' : ''}</div></div>
      <div><div class="k">Position</div><div class="v">${me?.race_position || '–'}<small>/${n || '–'}</small></div></div>
      <div><div class="k">Time left</div><div class="v">${clock(left)}</div></div>
      <div><div class="k">Last lap</div><div class="v ${tone(last, ob, best)}">${t(last)}</div></div>
      <div><div class="k">Best lap</div><div class="v ${tone(best, ob, best)}">${t(best)}</div></div>
      <div><div class="k">Overall best</div><div class="v purple">${t(ob)}</div></div>`;
  }

  function renderBoard(s: Live) {
    const c = s.cars;
    if (!c) {
      $('pw-rows').innerHTML = `<tr><td colspan="12" class="muted">Other cars need the laptrace CSP app (apps/lua/laptrace).</td></tr>`;
      return;
    }
    const race = c.session_type === 3;
    $('pw-rows').innerHTML = c.cars.map((x, i) => {
      const pos = race && x.race_position > 0 ? x.race_position : i + 1;
      const change = race && x.start_position > 0 ? x.start_position - pos : 0;
      const chg = change > 0 ? `<span class="up">▲${change}</span>` : change < 0 ? `<span class="down">▼${-change}</span>` : '<span class="muted">=</span>';
      const split = (k: number) => {
        const v = x.last_splits[k];
        return `<td class="num ${tone(v, c.overall_best_splits[k], x.best_splits[k]) || (v > 0 ? 'yellow' : '')}">${sec(v)}</td>`;
      };
      return `<tr class="${x.index === c.player ? 'me' : ''}">
        <td class="pos">${pos}</td><td>${chg}</td>
        <td class="drv">${esc(x.name)}${x.in_pitlane ? ' <span class="pit">PIT</span>' : ''}</td>
        <td class="num">${x.pit_stops}</td><td class="num">L${x.lap_count + 1}</td>
        <td class="num">${i === 0 ? '' : x.gap_leader_s != null ? '+' + x.gap_leader_s.toFixed(2) : '–'}</td>
        <td class="num">${i === 0 ? '' : x.gap_ahead_s != null ? '+' + x.gap_ahead_s.toFixed(2) : '–'}</td>
        <td class="num ${x.best_lap_ms > 0 && x.best_lap_ms <= c.overall_best_ms ? 'purple' : ''}">${t(x.best_lap_ms)}</td>
        <td class="num ${tone(x.last_lap_ms, c.overall_best_ms, x.best_lap_ms) || (x.last_lap_ms > 0 ? 'yellow' : '')}">${t(x.last_lap_ms)}</td>
        ${split(0)}${split(1)}${split(2)}</tr>`;
    }).join('');
  }

  /** Nearest car ahead and behind on track (not in the standings), with time gaps at my pace. */
  function renderRelative(s: Live, me: Car | null) {
    const c = s.cars;
    if (!c || !me) { $('pw-rel').innerHTML = '<div class="pw-title">Track relative</div><div class="muted">–</div>'; return; }
    const pace = me.best_lap_ms || me.estimated_lap_ms || me.last_lap_ms || 90_000;
    let ahead: [Car, number] | null = null, behind: [Car, number] | null = null;
    for (const x of c.cars) {
      if (x.index === me.index || x.in_pitlane) continue;
      let d = x.spline - me.spline;
      if (d > 0.5) d -= 1;
      if (d < -0.5) d += 1;
      if (d > 0 && (!ahead || d < ahead[1])) ahead = [x, d];
      if (d < 0 && (!behind || d > behind[1])) behind = [x, d];
    }
    const side = (e: [Car, number] | null, label: 'ahead' | 'behind') => e
      ? `<div class="rel ${label}"><span class="rel-pos">${e[0].race_position || ''}</span> ${esc(e[0].name)} <b>${label === 'ahead' ? '+' : '−'}${(Math.abs(e[1]) * pace / 1000).toFixed(2)}</b> <span class="muted">${t(e[0].best_lap_ms)}</span>${trendChip(s.gap_trend?.[label as 'ahead' | 'behind'], e[0].index)}</div>`
      : `<div class="rel ${label} muted">no car ${label}</div>`;
    $('pw-rel').innerHTML = `<div class="pw-title">Track relative</div><div class="rel-row">${side(behind, 'behind')}<div class="rel-me">▲ you · ${t(me.best_lap_ms)}</div>${side(ahead, 'ahead')}</div>${rivalHtml(c)}`;
  }

  function renderLaps(s: Live, me: Car | null) {
    const est = s.predicted_ms ?? (me?.estimated_lap_ms || 0);
    const last = me?.last_lap_ms || s.graphics?.last_ms || 0;
    const best = me?.best_lap_ms || s.graphics?.best_ms || 0;
    const ob = s.cars?.overall_best_ms ?? 0;
    $('pw-laps').innerHTML = `
      <div class="lt yellow">${t(est)}<small>estimated lap${s.delta_ms != null ? ` (${s.delta_ms > 0 ? '+' : '−'}${(Math.abs(s.delta_ms) / 1000).toFixed(2)})` : ''}</small></div>
      <div class="lt ${tone(last, ob, best)}">${t(last)}<small>last lap</small></div>
      <div class="lt ${tone(best, ob, best)}">${t(best)}<small>best lap</small></div>
      <div class="rt-ideals">${idealHtml(s.gap_trend?.session_ideal_ms, s.ideal_ms)}</div>`;
  }

  function renderSectors(s: Live, me: Car | null) {
    const cur = s.graphics?.current_ms ?? me?.lap_time_ms ?? 0;
    if (!me) { $('pw-sectors').innerHTML = `<div class="lt">${t(cur)}<small>current lap</small></div>`; return; }
    const done = me.current_splits.slice(0, me.current_sector).reduce((a, b) => a + b, 0);
    const rows = [0, 1, 2].map((k) => {
      const v = k < me.current_sector ? me.current_splits[k] : k === me.current_sector ? cur - done : 0;
      const ref = me.best_splits[k];
      const d = k < me.current_sector && ref > 0 ? v - ref : null;
      const live = k === me.current_sector;
      return `<div class="sec-row ${live ? 'live' : ''}"><span class="muted">S${k + 1}</span> <b>${sec(v)}</b>${d != null ? ` <span class="${d > 0 ? 'slower' : 'faster'}">${d > 0 ? '+' : '−'}${(Math.abs(d) / 1000).toFixed(3)}</span>` : ''}</div>`;
    }).join('');
    $('pw-sectors').innerHTML = `<div class="lt yellow">${t(cur)}<small>current lap</small></div>${rows}`;
  }

  function renderTiles(s: Live) {
    const ic = s.incar;
    const tile = (label: string, v: string, cls: string) => `<div class="tile ${cls}"><div class="k">${label}</div><div class="v">${v}</div></div>`;
    $('pw-tiles').innerHTML = ic
      ? tile('TC', ic.tc_modes ? String(ic.tc) : '–', 'c-blue') + tile('ABS', ic.abs_modes ? String(ic.abs) : '–', 'c-yellow') +
        tile('BB', ic.brake_bias > 0 ? (ic.brake_bias * 100).toFixed(1) : '–', 'c-red') + tile('EB', ic.engine_brake_count ? String(ic.engine_brake) : '–', 'c-green') +
        tile('MAP', String(ic.fuel_map || '–'), 'c-grey')
      : '<div class="muted">needs the laptrace CSP app</div>';
  }

  function renderFuel(s: Live, me: Car | null) {
    const p = s.physics, ic = s.incar, g = s.graphics;
    if (!p) return;
    const avg = ic?.fuel_per_lap ?? 0;
    const lapsLeft = avg > 0 ? p.fuel / avg : 0;
    const pace = me?.best_lap_ms || me?.last_lap_ms || g?.best_ms || 0;
    const timeLeft = lapsLeft * pace;
    // Fuel needed to the end: lap races count laps, timed sessions count the clock.
    let toGo = 0;
    if (g?.number_of_laps) toGo = Math.max(0, g.number_of_laps - g.completed_laps);
    else if (pace > 0) toGo = Math.ceil((s.cars?.session_time_left_ms ?? g?.session_time_left_ms ?? 0) / pace) + 0;
    const margin = avg > 0 && toGo > 0 ? p.fuel - toGo * avg : null;
    $('pw-fuel').innerHTML = `
      <div><b class="${p.fuel < avg * 2 ? 'slower' : ''}">${p.fuel.toFixed(1)}</b><small>litres</small></div>
      <div><b>${avg > 0 ? avg.toFixed(2) : '–'}</b><small>avg / lap</small></div>
      <div><b>${avg > 0 ? lapsLeft.toFixed(1) : '–'}</b><small>laps</small></div>
      <div><b>${timeLeft > 0 ? clock(timeLeft) : '–'}</b><small>time left</small></div>
      <div><b class="${margin != null && margin < 0 ? 'slower' : 'faster'}">${margin != null ? (margin > 0 ? '+' : '') + margin.toFixed(1) : '–'}</b><small>at finish</small></div>`;
  }

  function renderPedals(p: NonNullable<Live['physics']>) {
    const bar = (v: number, c: string) => `<div class="pbar"><div style="height:${Math.round(Math.max(0, Math.min(1, v)) * 100)}%;background:${c}"></div></div>`;
    $('pw-pedals').innerHTML = bar(1 - (p.clutch ?? 1), '#4c9aff') + bar(p.brake, '#ff4d4d') + bar(p.gas, '#3ecf7a');
  }

  function line(ctx: CanvasRenderingContext2D, w: number, h: number, vals: number[], max: number, color: string) {
    ctx.strokeStyle = color; ctx.lineWidth = 1.5; ctx.beginPath();
    // Right-aligned: the newest sample sits at the right edge, history scrolls left.
    const n = vals.length;
    vals.forEach((v, i) => { const x = w - ((n - 1 - i) / 299) * w, y = h - (v / max) * (h - 4) - 2; if (i) ctx.lineTo(x, y); else ctx.moveTo(x, y); });
    ctx.stroke();
  }

  function sized(c: HTMLCanvasElement) {
    const dpr = window.devicePixelRatio || 1, w = c.clientWidth, h = c.clientHeight;
    if (c.width !== Math.round(w * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(h * dpr); }
    const ctx = c.getContext('2d')!;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    return { ctx, w, h };
  }

  function traces() {
    const a = sized($('pw-speed') as HTMLCanvasElement);
    line(a.ctx, a.w, a.h, speedHist.map((x) => x[0]), Math.max(100, ...speedHist.map((x) => x[0])), '#3ecf7a');
    line(a.ctx, a.w, a.h, speedHist.map((x) => x[1]), 1, '#ff4d4d');
    a.ctx.fillStyle = '#3ecf7a'; a.ctx.font = 'bold 13px system-ui';
    a.ctx.fillText(`${Math.round(speedHist[speedHist.length - 1]?.[0] ?? 0)} km/h`, a.w - 70, 14);
    const b = sized($('pw-gear') as HTMLCanvasElement);
    line(b.ctx, b.w, b.h, speedHist.map((x) => x[2]), 8, '#f5c542');
    line(b.ctx, b.w, b.h, speedHist.map((x) => x[1]), 1, '#ff4d4d');
    b.ctx.fillStyle = '#f5c542'; b.ctx.font = 'bold 13px system-ui';
    b.ctx.fillText(`gear ${speedHist[speedHist.length - 1]?.[2] ?? '–'}`, b.w - 60, 14);
  }

  function renderTyres(s: Live) {
    const p = s.physics;
    if (!p) return;
    const temp = (c: number) => (c < 65 ? 'cold' : c > 105 ? 'hot' : 'ok');
    $('pw-tyres').innerHTML = [0, 1, 2, 3].map((i) => `
      <div class="tyre-cell">
        <div class="psi">${p.tyre_psi[i].toFixed(1)}</div>${psiSetLine(i)}
        <div class="imo">${[p.tyre_temp_i[i], p.tyre_temp_m[i], p.tyre_temp_o[i]].map((v) => `<span class="${temp(v)}" title="${v.toFixed(0)}°C">${v.toFixed(0)}</span>`).join('')}</div>
        <div class="sub"><span class="${temp(p.tyre_core_c[i])}">core ${p.tyre_core_c[i].toFixed(0)}°</span> · wear ${p.tyre_wear[i].toFixed(1)}%</div>
        <div class="wl">${WHEELS[i]}</div>
      </div>`).join('');
  }

  /** Brakes, big: the number and a gauge on a blue → green → red scale. */
  function renderBrakes(s: Live) {
    const b = s.physics?.brake_temp_c;
    if (!b) return;
    $('pw-brakes').innerHTML = [0, 1, 2, 3].map((i) => {
      const c = b[i];
      return `
      <div class="brake-cell" style="background:${brakeColor(c, 0.22)};border-color:${brakeColor(c)}">
        <div class="wl">${WHEELS[i]}</div>
        <div class="bt" style="color:${brakeColor(c)}">${c.toFixed(0)}<small>°C</small></div>
        <div class="bs">${brakeState(c)}</div>
        <div class="bg"><div style="width:${(brakeFill(c) * 100).toFixed(1)}%;background:${brakeColor(c)}"></div></div>
      </div>`;
    }).join('');
    fitBrakes($('pw-brakes')); // #279: sized to the card, not the window
  }

  function renderDamage(s: Live) {
    if (isRally(s)) { $('pw-damage').innerHTML = rallyDamageHtml(); return; }
    const d = s.physics?.car_damage ?? s.incar?.damage ?? [0, 0, 0, 0, 0];
    const z = (v: number) => (v > 0.5 ? `<b class="slower">${v.toFixed(0)}</b>` : 'OK');
    $('pw-damage').innerHTML = `
      <div class="dmg"><div class="front">${z(d[0])}<small>front</small></div><div class="left">${z(d[2])}<small>left</small></div>
      <div class="car"></div><div class="right">${z(d[3])}<small>right</small></div><div class="rear">${z(d[1])}<small>rear</small></div></div>`;
  }

  function psiChart() {
    const { ctx, w, h } = sized($('pw-psi') as HTMLCanvasElement);
    const all = psiHist.flat();
    if (!all.length) return;
    const lo = Math.min(...all) - 0.3, hi = Math.max(...all) + 0.3;
    const colors = ['#ff4d4d', '#ff8b3d', '#4c9aff', '#a970ff'];
    psiHist.forEach((v, i) => {
      ctx.strokeStyle = colors[i]; ctx.lineWidth = 1.5; ctx.beginPath();
      v.forEach((x, k) => { const px = w - ((v.length - 1 - k) / 299) * w, py = h - 14 - ((x - lo) / (hi - lo)) * (h - 22); if (k) ctx.lineTo(px, py); else ctx.moveTo(px, py); });
      ctx.stroke();
      ctx.fillStyle = colors[i]; ctx.font = '11px system-ui';
      ctx.fillText(`${WHEELS[i]} ${v[v.length - 1]?.toFixed(1) ?? ''}`, 4 + i * 58, h - 2);
    });
  }

  function connect() {
    if (closed) return;
    ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/live`);
    ws.onmessage = (e) => render(JSON.parse(e.data) as Live);
    ws.onclose = () => { if (!closed) setTimeout(connect, 1000); };
  }
  connect();
  app.querySelector('.pw')!.addEventListener('dblclick', () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void document.documentElement.requestFullscreen();
  });
  return () => { closed = true; ws?.close(); coach.destroy(); leaveEngineer(); stopPressure(); leaveStrategy(); leaveFuelAdd(); leaveGoals(); leavePlan(); leaveCornerCoach(); leaveDrill(); leaveDebrief(); leaveAwake(); leaveBridge(); idle.destroy(); document.body.classList.remove('dash-mode'); };
}

/** Track map with every car numbered by position; outline from the PB lap or the player's trail. */
function trackMap(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext('2d')!;
  let outline: Array<[number, number]> = [];
  let outlineId: number | null = null, loading = false;
  const trail: Array<[number, number]> = [];
  return {
    update(s: Live) {
      if (s.ref_lap_id != null && s.ref_lap_id !== outlineId && !loading) {
        loading = true;
        fetch(`/api/laps/${s.ref_lap_id}/samples`).then((r) => r.json()).then((d: { x: number[]; z: number[] }) => {
          outline = stageLine(d.x.map((x, i) => [x, d.z[i]] as [number, number])).filter((_, i) => i % 3 === 0);
          outlineId = s.ref_lap_id;
        }).catch(() => {}).finally(() => { loading = false; });
      }
      const cars = s.cars?.cars ?? [];
      const me = cars.find((c) => c.index === s.cars?.player);
      const g = s.graphics;
      const mine: [number, number] | null = me ? [me.x, me.z] : g && g.status === 2 ? [g.coords[0], g.coords[2]] : null;
      if (mine && (mine[0] !== 0 || mine[1] !== 0) && outlineId == null) {
        const l = trail[trail.length - 1];
        if (!l || Math.hypot(mine[0] - l[0], mine[1] - l[1]) > 5) trail.push(mine);
      }
      const dpr = window.devicePixelRatio || 1, w = canvas.clientWidth, h = canvas.clientHeight;
      if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr); }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      const line = outline.length ? outline : trail;
      const pts = line.length > 1 ? line : cars.map((c) => [c.x, c.z] as [number, number]);
      if (!pts.length) return;
      let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
      for (const [x, y] of pts) { x0 = Math.min(x0, x); x1 = Math.max(x1, x); y0 = Math.min(y0, y); y1 = Math.max(y1, y); }
      const pad = 24, k = Math.min((w - 2 * pad) / (x1 - x0 || 1), (h - 2 * pad) / (y1 - y0 || 1));
      const ox = (w - (x1 - x0) * k) / 2, oy = (h - (y1 - y0) * k) / 2;
      const P = (x: number, y: number): [number, number] => [ox + (x - x0) * k, oy + (y - y0) * k];
      if (line.length > 1) {
        ctx.strokeStyle = '#3a414d'; ctx.lineWidth = 7; ctx.lineJoin = ctx.lineCap = 'round';
        ctx.beginPath(); line.forEach(([x, y], i) => { const [px, py] = P(x, y); if (i) ctx.lineTo(px, py); else ctx.moveTo(px, py); }); ctx.stroke();
        if (isRally(s)) drawStageEnds(ctx, line, P);
      }
      const race = s.cars?.session_type === 3;
      cars.forEach((c, i) => {
        if (c.index === me?.index) return;
        const [px, py] = P(c.x, c.z);
        ctx.fillStyle = c.in_pitlane ? '#5a6270' : '#e05a8a';
        ctx.beginPath(); ctx.arc(px, py, 8, 0, Math.PI * 2); ctx.fill();
        ctx.fillStyle = '#fff'; ctx.font = 'bold 9px system-ui'; ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
        ctx.fillText(String(race && c.race_position > 0 ? c.race_position : i + 1), px, py + 0.5);
      });
      if (mine) {
        const [px, py] = P(mine[0], mine[1]);
        ctx.fillStyle = '#f5c542'; ctx.strokeStyle = '#0b0e12'; ctx.lineWidth = 2;
        ctx.beginPath(); ctx.arc(px, py, 10, 0, Math.PI * 2); ctx.fill(); ctx.stroke();
        ctx.fillStyle = '#0b0e12'; ctx.font = 'bold 10px system-ui'; ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
        ctx.fillText(String(me?.race_position || ''), px, py + 0.5);
      }
    },
  };
}
