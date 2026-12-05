// Phone dashboard (#/phone): a landscape layout for a phone mounted over the
// wheel (designed on an iPhone XR, 896×414 pt). Big gear, shift-light RPM
// bar, speed, pedals, delta to best, and lap / last / best / position.
// Install with Safari ▸ Share ▸ Add to Home Screen to run full screen.

import { fmtDelta, fmtLap } from './api';
import { LiveCoach } from './livecoach';
import { mountPhoneGoals } from './goals';
import { mountPlanLine } from './plan';
import { mountAwake } from './awake';
import { launchLink } from './phonelaunch';
import { mountIdleScreen } from './idlescreen';
import { mountRallyStrip, withRallyDelta } from './rallylive'; // AC Rally: stage delta, splits, distance to go

interface Live {
  game?: string | null;
  connected: boolean;
  gear: string | null;
  physics: { speed_kmh: number; rpm: number; gas: number; brake: number; clutch: number; fuel: number } | null;
  graphics: { status: number; current_ms: number; last_ms: number; best_ms: number; completed_laps: number; norm_pos: number; sector_index: number } | null;
  statics: { max_rpm: number; track_length_m: number } | null;
  delta_ms: number | null;
  ref_lap_ms: number | null;
  ref_lap_id: number | null;
  predicted_ms: number | null;
  cars: { player: number; session_type: number; cars: Array<{ index: number; race_position: number }> } | null;
}

const SEGMENTS = 16;

export function showPhone(app: HTMLElement): () => void {
  document.body.classList.add('dash-mode', 'phone-mode');
  app.innerHTML = `
    <div class="ph">
      <div class="ph-rpm">${'<div class="seg"></div>'.repeat(SEGMENTS)}</div>
      <div class="ph-left">
        <div class="ph-speed" id="p-speed">–</div><div class="ph-lbl">km/h</div>
        <div class="ph-pedals">
          <div class="pb"><div id="p-clutch" style="background:#4c9aff"></div></div>
          <div class="pb"><div id="p-brake" style="background:#ff4d4d"></div></div>
          <div class="pb"><div id="p-gas" style="background:#3ecf7a"></div></div>
        </div>
      </div>
      <div class="ph-gear" id="p-gear">–</div>
      <div class="ph-right">
        <div class="ph-lbl">vs best</div>
        <div class="ph-delta" id="p-delta">–</div>
        <div class="ph-lbl" id="p-pred"></div>
      </div>
      <div class="ph-bottom">
        <div><div class="ph-lbl">Lap</div><div class="ph-v" id="p-cur">–</div></div>
        <div><div class="ph-lbl">Last</div><div class="ph-v" id="p-last">–</div></div>
        <div><div class="ph-lbl">Best</div><div class="ph-v" id="p-best">–</div></div>
        <div><div class="ph-lbl">Pos</div><div class="ph-v" id="p-pos">–</div></div>
      </div>
      <div class="ph-status" id="p-status"></div>
    </div>`;
  const $ = (id: string) => app.querySelector<HTMLElement>('#' + id)!;
  const segs = [...app.querySelectorAll<HTMLElement>('.ph-rpm .seg')];
  const root = app.querySelector<HTMLElement>('.ph')!;
  const coach = new LiveCoach(root, 'phone');
  const leaveGoals = mountPhoneGoals(root);
  const leavePlan = mountPlanLine(root, 'ph-plan');
  const leaveAwake = mountAwake(root, 'phone');
  const idle = mountIdleScreen(); // driver name and number while no game runs
  root.append(launchLink('phone'));
  const rallyStrip = mountRallyStrip(root, 'phone', 2);
  root.classList.add('ph-idle'); // the Launch button shows until the game sends data

  // Tell the driver how to get rid of Safari's bars if it is not running as a home-screen app.
  const standalone = (navigator as Navigator & { standalone?: boolean }).standalone === true || matchMedia('(display-mode: standalone), (display-mode: fullscreen)').matches;
  if (!standalone && /iPhone|iPad/.test(navigator.userAgent)) {
    $('p-status').textContent = 'For full screen: Share ▸ Add to Home Screen, then open laptrace from the icon.';
  }

  function render(s: Live) {
    s = withRallyDelta(s); rallyStrip.update(s);
    coach.update(s);
    idle.update(s.connected);
    root.classList.toggle('ph-idle', !s.connected);
    const p = s.physics, g = s.graphics;
    if (!s.connected) $('p-status').textContent = 'waiting for the game…';
    else if ($('p-status').textContent === 'waiting for the game…') $('p-status').textContent = '';
    if (!p || !g) return;
    $('p-speed').textContent = p.speed_kmh.toFixed(0);
    $('p-gear').textContent = s.gear ?? '–';
    $('p-gas').style.height = `${Math.round(p.gas * 100)}%`;
    $('p-brake').style.height = `${Math.round(p.brake * 100)}%`;
    $('p-clutch').style.height = `${Math.round((1 - (p.clutch ?? 1)) * 100)}%`;
    const frac = Math.min(1, p.rpm / (s.statics?.max_rpm || 8000));
    const lit = Math.round(frac * SEGMENTS);
    root.classList.toggle('shift', frac >= 0.95);
    segs.forEach((e, i) => { e.className = 'seg' + (i < lit ? (i < SEGMENTS * 0.6 ? ' g' : i < SEGMENTS * 0.85 ? ' y' : ' r') : ''); });
    const live = g.status === 2;
    $('p-cur').textContent = live ? fmtLap(g.current_ms) : '–';
    $('p-last').textContent = g.last_ms > 0 ? fmtLap(g.last_ms) : '–';
    const best = s.ref_lap_ms ?? (g.best_ms > 0 ? g.best_ms : 0);
    $('p-best').textContent = best ? fmtLap(best) : '–';
    const c = s.cars, me = c?.cars.find((x) => x.index === c.player);
    $('p-pos').textContent = me && me.race_position > 0 ? `${me.race_position}/${c!.cars.length}` : '–';
    const d = $('p-delta');
    if (s.delta_ms != null && live) {
      d.textContent = fmtDelta(s.delta_ms);
      d.className = 'ph-delta ' + (s.delta_ms > 0 ? 'slower' : 'faster');
      $('p-pred').textContent = s.predicted_ms ? `→ ${fmtLap(s.predicted_ms)}` : '';
    } else {
      d.textContent = '–';
      d.className = 'ph-delta';
      $('p-pred').textContent = '';
    }
  }

  let ws: WebSocket | null = null;
  let closed = false;
  const connect = () => {
    if (closed) return;
    ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/live`);
    ws.onmessage = (e) => render(JSON.parse(e.data) as Live);
    ws.onclose = () => { if (!closed) setTimeout(connect, 1000); };
  };
  connect();
  // iOS pauses the page when the screen locks; reconnect at once when it comes back.
  const onVisible = () => { if (document.visibilityState === 'visible' && ws?.readyState !== WebSocket.OPEN) { ws?.close(); connect(); } };
  document.addEventListener('visibilitychange', onVisible);
  return () => {
    closed = true;
    ws?.close();
    coach.destroy();
    leaveGoals();
    leavePlan();
    leaveAwake();
    idle.destroy();
    rallyStrip.destroy();
    document.removeEventListener('visibilitychange', onVisible);
    document.body.classList.remove('dash-mode', 'phone-mode');
  };
}
