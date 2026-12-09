import 'uplot/dist/uPlot.min.css';
import './theme.css';
import './style.css';
import uPlot from 'uplot';
import { attachCard, type CardSpec } from './chartcard';
import { comboKey, driverLabel, fmtDelta, fmtLap, getSettings, idealSamples, lapIdeal, lapSamples, lapSetup, listLaps, pretty, putSettings, type Ideal, type Lap } from './api';
import { applyShow, lapsChips, loadShow } from './lapsfilter';
import { diffSetups, type InCar, type LapSetup } from './setup';
import { coach, type Corner } from './coach';
import { trackCornerList } from './corners';
import './coach.css';
import { applyFilter, FILTER_KEY, loadFilter, type LapFilter } from './filters';
import { delta, deriveSectors, grid, lossRate, resample, smoothLine, type Resampled } from './compare';
import { drawTrackMap, type TrackMap } from './map';
import { showDash } from './dash';
import { showPitwall } from './pitwall';
import { showPhone } from './phone';
import { showSession, showSessions } from './sessions';
import { motecLapLinks, motecPanel } from './motec';
import { cspGhostPin } from './cspghost';
import { showSetups } from './setups';
import { parseFxHash, showSetupFx } from './setupfx';
import { showSetupSim } from './setupsim'; // setup ideas from the simulated car (#248)
import { cornerView, followView, type TrackEdges } from './cornerview';
import { fetchIdealLine, idealLayer, type IdealLayer } from './idealline';
import { startVersionWarnings } from './versionwarn';
import { showHealth } from './health';
import { mountNav, previousHash } from './nav';
import { pageHead } from './pagehead';
import { showHome } from './home';
import { exportLink, importBadge, importButton, importedBest } from './share';
import { at, createReplay, type Replay } from './replay';
import { showVideo, videoPanel } from './video';
import { autoplay, cutAtOff, dnfText, ghostBadge, isGhost, watchLink } from './ghostplay';
import { showShaker } from './shaker';
import { showLights } from './lightspage'; // #347
import { progressLink, showProgress } from './progress';
import { showTraining } from './training'; // #307
import { showWheel } from './wheel';
import { parseTrackHash, showTrack, showTracks, trackLink } from './trackpage';
import { carLink, parseCarHash, showCar, showCars } from './carpage'; // #284
import { showIncidents } from './offtrack';
import { showWeekly } from './weekly';
import { showRaces } from './races';
import { showSettings } from './notify';
import { cornerWheels, drawWheelMarkers, eventsOf, wheelLegend, type WheelEvent } from './lockups';
import { trailPanel } from './trail';
import { lapFundamentals } from './fundamentals';
import { drawOffMarkers, lapOffs, offLegend, wheelEventsOnly } from './limits';
import { cornerBalance } from './handling';
import { brakePanel } from './brakepoints';
import { isExcluded, loadShowExcluded, showExcludedToggle, visible } from './exclude';
import { showMastery } from './mastery';
import { showAchievements } from './achievements';
import { showRatings } from './ratings';
import { showEvo, showEvoFreeRoam, showEvoLaunch } from './evomods';
import { showAcLaunch } from './aclaunch';
import { showAccLaunch } from './acclaunch';
import { showRallyLaunch } from './rallylaunch';
import { showTrackBrief } from './trackbrief'; // #345
import { showEvoSetups } from './evosetups';
import { showPhoneLaunch } from './phonelaunch';
import { showCarCompare } from './carcompare';
import { compare3d } from './replay3dcompare';
import { SIM_ID, simLap, simSamples, simSection, simSummary } from './simlap';
import { isRally, showStages, stageHref } from './stages';
import { showMlDrive } from './mldrive';
import { rlTipsPanel } from './rlcoach';
import { rlShadowPanel, showRlShadow } from './rlshadow';
import { mountPalette } from './palette';
import { mountWhatsNew, showWhatsNew } from './whatsnew';
import { showOverlayBuilder } from './overlay';
import { firstRunRedirect, showFirstRun } from './firstrun';
import { mountBackground } from './background'; // page background picture (#271)
import { showChallenge } from './challengepage'; // Achievements ▸ Weekly challenge
import { clipThis, showClips } from './clips'; // highlight clips (#305)

const app = document.getElementById('app')!;
const A_COLOR = '#4c9aff';
const B_COLOR = '#ff8b3d';


let leaveDash: (() => void) | null = null;

function route() {
  leaveDash?.();
  leaveDash = null;
  if (location.hash.startsWith('#/dash')) {
    leaveDash = showDash(app);
    return;
  }
  if (location.hash.startsWith('#/phone')) {
    leaveDash = showPhone(app);
    return;
  }
  if (/^#\/launch(\?|$)/.test(location.hash)) {
    leaveDash = showPhoneLaunch(app);
    return;
  }
  if (location.hash.startsWith('#/shaker')) {
    leaveDash = showShaker(app);
    return;
  }
  if (location.hash.startsWith('#/lights')) {
    leaveDash = showLights(app); // WLED lights (#347)
    return;
  }
  if (location.hash.startsWith('#/rl-shadow')) {
    leaveDash = showRlShadow(app); // #241
    return;
  }
  if (location.hash.startsWith('#/ml-driver')) {
    leaveDash = showMlDrive(app);
    return;
  }
  if (location.hash.startsWith('#/firstrun')) {
    leaveDash = showFirstRun(app); // #256
    return;
  }
  if (location.hash.startsWith('#/health')) {
    leaveDash = showHealth(app);
    return;
  }
  if (location.hash.startsWith('#/pitwall')) {
    leaveDash = showPitwall(app);
    return;
  }
  const sm = location.hash.match(/^#\/sessions(?:\/(\d+))?/);
  if (sm) return void (sm[1] ? showSession(app, Number(sm[1])) : showSessions(app));
  if (location.hash.startsWith('#/cars/compare')) return void showCarCompare(app);
  if (/^#\/cars(\/?$|\?)/.test(location.hash)) return void showCars(app); // Analyse ▸ Cars (#282, #284)
  if (location.hash.startsWith('#/car/')) { const c = parseCarHash(location.hash); return void (c ? showCar(app, c) : showCars(app)); }
  if (location.hash.startsWith('#/setupsim')) return void showSetupSim(app);
  if (location.hash.startsWith('#/setups')) return void showSetups(app);
  if (location.hash.startsWith('#/setupfx')) { const c = parseFxHash(location.hash); return void (c ? showSetupFx(app, c) : showSetups(app)); }
  if (location.hash.startsWith('#/progress')) return void showProgress(app);
  if (location.hash.startsWith('#/training')) return void showTraining(app);
  if (location.hash.startsWith('#/wheel')) return void showWheel(app); // Car ▸ Wheel (#309)
  if (location.hash.startsWith('#/incidents/')) return void showIncidents(app);
  if (location.hash.startsWith('#/brief/')) return void showTrackBrief(app); // #345
  if (location.hash.startsWith('#/track')) { const t = parseTrackHash(location.hash); return void (t ? showTrack(app, t) : showTracks(app)); }
  if (location.hash.startsWith('#/weekly')) return void showWeekly(app);
  if (location.hash.startsWith('#/mastery')) return void showMastery(app);
  if (location.hash.startsWith('#/challenge')) return void showChallenge(app); // Achievements ▸ Weekly challenge
  if (location.hash.startsWith('#/achievements')) return void showAchievements(app);
  if (location.hash.startsWith('#/ratings')) return void showRatings(app);
  if (location.hash.startsWith('#/races')) return void showRaces(app);
  if (location.hash.startsWith('#/stages')) return void showStages(app);
  if (location.hash.startsWith('#/settings')) return void showSettings(app);
  if (location.hash.startsWith('#/video')) return void showVideo(app);
  if (location.hash.startsWith('#/clips')) return void showClips(app); // #305
  if (location.hash.startsWith('#/whatsnew')) return void showWhatsNew(app);
  if (location.hash.startsWith('#/overlay')) return void showOverlayBuilder(app);
  if (location.hash.startsWith('#/livery')) return void import('./livery').then((m) => m.showLivery(app)); // livery editor, its own lazy chunk
  if (location.hash.startsWith('#/ac/launch')) return void showAcLaunch(app);
  if (location.hash.startsWith('#/acc/launch')) return void showAccLaunch(app);
  if (location.hash.startsWith('#/rally/launch')) return void showRallyLaunch(app); // #76
  if (location.hash.startsWith('#/evo/setups')) return void showEvoSetups(app);
  if (location.hash.startsWith('#/evo/launch')) return void showEvoLaunch(app);
  if (location.hash.startsWith('#/evo/freeroam')) return void showEvoFreeRoam(app);
  if (location.hash.startsWith('#/evo')) return void showEvo(app);
  const r3 = location.hash.match(/^#\/replay3d\/(\d+)/); // 3D replay (#308), its own lazy chunk
  if (r3) return void import('./replay3d').then((m) => m.showReplay3d(app, Number(r3[1])));
  const m = location.hash.match(/^#\/compare\/(\d+|ideal|sim)\/(\d+)/);
  if (m) void showCompare(m[1] === 'ideal' || m[1] === 'sim' ? m[1] : Number(m[1]), Number(m[2]));
  else if (location.hash.startsWith('#/laps')) void showLaps();
  else void showHome(app);
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

// ---------------------------------------------------------------- laps list

async function showLaps() {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading laps…'));
  let all: Lap[];
  try {
    all = await listLaps(1000);
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load laps: ${e}`));
    return;
  }
  if (all.length === 0) {
    app.replaceChildren(el('p', { class: 'muted' }, 'No laps yet. Drive a lap in AC and it appears here, or '), importButton(() => void showLaps()));
    return;
  }
  const f = loadFilter();
  const picked: { a?: number; b?: number } = {};
  const bar = el('div', { class: 'pickbar' });
  const listBox = el('div', {});

  const select = (label: string, value: string, options: Array<[string, string]>, onChange: (v: string) => void) => {
    const sel = el('select', {}, ...options.map(([v, t]) => {
      const o = el('option', { value: v }, t);
      if (v === value) o.setAttribute('selected', '');
      return o;
    }));
    sel.onchange = () => onChange((sel as HTMLSelectElement).value);
    return el('label', { class: 'filter' }, el('span', { class: 'muted' }, label), sel);
  };
  const check = (label: string, value: boolean, onChange: (v: boolean) => void) => {
    const box = el('input', { type: 'checkbox' }) as HTMLInputElement;
    box.checked = value;
    box.onchange = () => onChange(box.checked);
    return el('label', { class: 'filter' }, box, label);
  };
  const tracks = [...new Map(all.map((l) => [`${l.track}|${l.layout}`, `${pretty(l.track)}${l.layout ? ' · ' + pretty(l.layout) : ''}`])).entries()].sort((x, y) => x[1].localeCompare(y[1]));
  const cars = [...new Map(all.filter((l) => !f.track || `${l.track}|${l.layout}` === f.track).map((l) => [l.car, pretty(l.car)])).entries()].sort((x, y) => x[1].localeCompare(y[1]));
  const set = (patch: Partial<LapFilter>) => {
    Object.assign(f, patch);
    localStorage.setItem(FILTER_KEY, JSON.stringify(f));
    void showLaps();
  };
  const filters = el('div', { class: 'filters' },
    select('Track', f.track, [['', 'All tracks'], ...tracks], (v) => set({ track: v, car: '' })),
    select('Car', f.car, [['', 'All cars'], ...cars], (v) => set({ car: v })),
    select('When', f.when, [['all', 'Any time'], ['week', 'Last 7 days'], ['today', 'Today']], (v) => set({ when: v as LapFilter['when'] })),
    check('Other drivers', f.others !== false, (v) => set({ others: v })),
  );
  // Server-side switch: keep every lap of every car (default: fastest + winner only).
  const keepAll = el('input', { type: 'checkbox' }) as HTMLInputElement;
  keepAll.disabled = true;
  getSettings().then((st) => { keepAll.checked = st.keep_all_cars; keepAll.disabled = false; }).catch(() => {});
  keepAll.onchange = () => { void putSettings({ keep_all_cars: keepAll.checked }).catch(() => { keepAll.checked = !keepAll.checked; }); };
  filters.append(el('label', { class: 'filter keepall', title: 'Off: only the fastest lap by another driver and the race winner\'s laps are kept. On: every lap of every car (about 30 MB per race).' }, keepAll, 'Keep whole race (all cars)'));
  filters.append(showExcludedToggle(all.filter(isExcluded).length, () => void showLaps()));
  // Pit/out, RL driver and invalid laps: the chips (#224) replace the old valid-only / hide-out-laps boxes.
  const base = visible(applyFilter(all, { ...f, validOnly: false, hideOutLaps: false }), loadShowExcluded());
  const laps = applyShow(base, loadShow());

  const importBtn = importButton(() => void showLaps());
  const renderBar = () => {
    bar.replaceChildren(
      el('span', {}, 'Pick two laps of the same car and track: '),
      el('span', { class: 'chip a' }, picked.a ? `A #${picked.a}` : 'A –'),
      el('span', { class: 'chip b' }, picked.b ? `B #${picked.b}` : 'B –'),
    );
    if (picked.a && picked.b) {
      bar.append(el('a', { class: 'button', href: `#/compare/${picked.a}/${picked.b}` }, 'Compare'));
    }
    bar.append(el('span', { class: 'muted count' }, `${laps.length} of ${all.length} laps`));
  };
  renderBar();

  const groups = new Map<string, Lap[]>();
  for (const l of laps) {
    const k = comboKey(l);
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k)!.push(l);
  }
  // The personal best is per car/track over every lap, so "vs best" works even when the PB is filtered out.
  const bestByCombo = new Map(all.filter((l) => l.personal_best).map((l) => [comboKey(l), l]));
  // The fastest valid lap by another driver, per car/track.
  const fastestOther = new Map<string, Lap>();
  for (const l of all) {
    if (l.source === 'player' || l.source === 'import' || isGhost(l) || !l.valid || l.kind !== 'timed' || isExcluded(l)) continue;
    const k = comboKey(l), cur = fastestOther.get(k);
    if (!cur || l.lap_ms < cur.lap_ms) fastestOther.set(k, l);
  }
  const shared = importedBest(all, comboKey);
  for (const [key, ls] of groups) {
    const first = ls[0];
    const best = bestByCombo.get(key);
    const table = el('table', { class: 'laps' });
    table.append(el('tr', {}, ...['', 'Driver', isRally(first) ? 'Run' : 'Lap', 'Time', 'Sectors', 'Status', 'When', ''].map((h) => el('th', {}, h))));
    const fastest = fastestOther.get(key);
    for (const l of ls) {
      const pickA = el('button', { class: 'mini a', title: 'Use as lap A' }, 'A');
      const pickB = el('button', { class: 'mini b', title: 'Use as lap B' }, 'B');
      pickA.onclick = () => { picked.a = l.id; renderBar(); };
      pickB.onclick = () => { picked.b = l.id; renderBar(); };
      const status = l.valid ? 'valid' : (l.invalid_reason ?? 'invalid');
      const links = el('span', { class: 'links' });
      const mine = l.source === 'player';
      if (best && best.id !== l.id) links.append(el('a', { href: `#/compare/${best.id}/${l.id}` }, 'vs best'));
      if (l.personal_best && !isRally(l)) links.append(el('a', { href: `#/compare/ideal/${l.id}` }, 'vs ideal'), el('a', { href: `#/compare/sim/${l.id}`, title: 'Against a lap simulated from this car\'s limits' }, 'vs sim'));
      if (mine && fastest) links.append(el('a', { href: `#/compare/${fastest.id}/${l.id}`, title: `${fastest.driver}, ${fmtLap(fastest.lap_ms)}` }, 'vs fastest driver'));
      if (mine) for (const s of shared.get(key) ?? []) links.append(el('a', { href: `#/compare/${s.id}/${l.id}`, title: `${s.driver}'s shared lap, ${fmtLap(s.lap_ms)}` }, `vs ${s.driver}`));
      links.append(exportLink(l));
      const badges = (l.tag ?? '').split(' ').filter(Boolean).map((t) =>
        el('span', { class: `badge ${t}`, title: t === 'winner' ? 'Race winner' : t === 'fastest' ? 'Fastest lap by another driver' : 'Kept with the whole race' },
          t === 'winner' ? '🏆' : t === 'fastest' ? '⚡' : '◦'));
      const imported = l.source === 'import';
      if (imported) badges.push(importBadge());
      if (isGhost(l)) { badges.push(ghostBadge(l)); const w = watchLink(l, best); if (w) links.prepend(w); }
      table.append(
        el('tr', { class: (l.valid ? '' : 'invalid') + (mine ? '' : imported ? ' imported' : ' other') + (isExcluded(l) ? ' excluded' : '') },
          el('td', {}, pickA, pickB),
          el('td', { class: mine ? '' : imported ? 'drv-imported' : 'drv-other' }, driverLabel(l), ...badges),
          el('td', {}, `#${l.lap_number}`),
          el('td', { class: 'num' }, fmtLap(l.lap_ms), l.personal_best ? el('span', { class: 'pb' }, ' 🏁 PB') : ''),
          el('td', { class: 'num muted' }, l.sector_ms.length > 1 ? l.sector_ms.map(fmtLap).join(' · ') : ''),
          el('td', {}, status),
          el('td', { class: 'muted' }, new Date(l.recorded_at).toLocaleString()),
          el('td', {}, links),
        ),
      );
    }
    listBox.append(
      el('section', { class: 'combo' },
        el('h2', {}, trackLink(first, `${pretty(first.track)}${first.layout ? ' · ' + pretty(first.layout) : ''}`),
          el('span', { class: 'muted' }, ' — ', carLink(first), ` · ${first.game.toUpperCase()} · ${ls.length} ${isRally(first) ? 'run' : 'lap'}${ls.length === 1 ? '' : 's'}`), progressLink(first), isRally(first) ? el('a', { class: 'prog-link', href: stageHref(first) }, 'Stage runs') : ''),
        table),
    );
  }
  if (laps.length === 0) listBox.append(el('p', { class: 'muted' }, 'No laps match these filters.'));
  app.replaceChildren(pageHead({ title: 'Laps', sub: 'Every lap, grouped by car and track. Pick a lap A and a lap B to compare them.', actions: [importBtn] }), filters, lapsChips(base, () => void showLaps()), bar, listBox);
}

// ---------------------------------------------------------------- compare

const charts: uPlot[] = [];
let trackMap: TrackMap | null = null;
let replay: Replay | null = null;
/** Space bar on the compare page: play/pause the ghost replay. */
let onReplayKey: ((e: KeyboardEvent) => void) | null = null;
window.addEventListener('keydown', (e) => {
  if (e.code !== 'Space' || !location.hash.startsWith('#/compare') || !onReplayKey) return;
  const t = e.target as HTMLElement | null;
  if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable)) return;
  e.preventDefault();
  onReplayKey(e);
});

async function showCompare(aId: number | 'ideal' | 'sim', bId: number) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading laps…'));
  let laps: Lap[];
  try {
    laps = await listLaps(1000);
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `${e}`));
    return;
  }
  const b = laps.find((l) => l.id === bId);
  const ideal = b ? await lapIdeal(b.id).catch(() => null) : null;
  const isIdeal = aId === 'ideal';
  const isSim = aId === 'sim';
  const sim = isSim && b ? await simSummary(b.id).catch(() => null) : null;
  // The theoretical best as a virtual lap A: stitched from the best mini-sectors.
  const a: Lap | undefined = isIdeal
    ? b && ideal?.ideal_ms != null
      ? { ...b, id: -1, lap_number: 0, lap_ms: ideal.ideal_ms, sector_ms: [], valid: true, kind: 'timed', invalid_reason: null, personal_best: false, has_setup: false, source: 'player', tag: null }
      : undefined
    : isSim ? (b && sim ? simLap(b, sim) : undefined) : laps.find((l) => l.id === aId);
  if (!a || !b) {
    app.replaceChildren(el('p', { class: 'error' }, isIdeal ? 'No theoretical best yet for this car and track (needs a valid lap).' : isSim ? 'No simulated lap yet for this car and track (needs valid laps).' : 'One of those laps no longer exists.'), el('a', { href: '#/laps' }, 'Back to laps'));
    return;
  }
  const edgesP = fetch(`/api/track-edges?game=${encodeURIComponent(b.game)}&track=${encodeURIComponent(b.track)}&layout=${encodeURIComponent(b.layout)}`)
    .then((r) => (r.ok ? (r.json() as Promise<TrackEdges>) : null))
    .catch(() => null);
  const cornersP = trackCornerList(b.game, b.track, b.layout);
  const idealP = fetchIdealLine(b.game, b.track, b.layout);
  const [sa, sb, setupA, setupB] = await Promise.all([
    isIdeal ? idealSamples(b.id) : isSim ? simSamples(b.id) : lapSamples(a.id),
    lapSamples(b.id),
    isIdeal || isSim ? Promise.resolve(null) : lapSetup(a.id).catch(() => null),
    lapSetup(b.id).catch(() => null),
  ]);
  const len = a.track_length_m || b.track_length_m || 1000;
  const g = grid(len, 2);
  const ra = isIdeal ? smoothLine(resample(sa, len, g)) : resample(sa, len, g);
  const rb = resample(sb, len, g);
  const dl = delta(ra, rb);
  cutAtOff(b, sb.pos, len, rb, dl);
  // AC gives no splits for a session's first lap; place them from the other lap.
  const estimated = new Set<string>();
  if (a.sector_ms.length < 2 && b.sector_ms.length >= 2) {
    a.sector_ms = deriveSectors(rb, b.sector_ms, ra, a.lap_ms);
    estimated.add('a');
  } else if (b.sector_ms.length < 2 && a.sector_ms.length >= 2) {
    b.sector_ms = deriveSectors(ra, a.sector_ms, rb, b.lap_ms);
    estimated.add('b');
  }

  for (const c of charts.splice(0)) c.destroy();
  trackMap?.destroy();
  trackMap = null;
  replay?.destroy();
  replay = null;
  onReplayKey = null;

  const from = previousHash().match(/^#\/sessions\/(\d+)/);
  const top = pageHead({
    crumbs: from
      ? [{ label: 'Sessions', href: '#/sessions' }, { label: 'Session', href: `#/sessions/${from[1]}` }, { label: 'Compare' }]
      : [{ label: 'Laps', href: '#/laps' }, { label: 'Compare' }],
    title: `${pretty(a.track)}${a.layout ? ' · ' + pretty(a.layout) : ''}`,
    sub: a.car === b.car ? carLink(a) : [carLink(a), ' vs ', carLink(b)],
    actions: [motecLapLinks([['A', a], ['B', b]]), cspGhostPin(b), el('a', { class: 'btn ghost sm', href: `#/replay3d/${b.id}${a.id > 0 ? `?ghost=${a.id}` : ''}`, title: 'Lap B in 3D, lap A as its ghost' }, '3D replay'), clipThis([['A', a], ['B', b]])],
  });
  const info = el('div', { class: 'cmp-info' },
    el('div', { class: 'legend' },
      el('span', { class: 'chip a' }, isIdeal ? `A Ideal lap · ${fmtLap(a.lap_ms)}` : isSim ? `A Sim lap · ${fmtLap(a.lap_ms)}` : `A ${a.source === 'player' ? '' : a.driver + ' '}#${a.lap_number} · ${fmtLap(a.lap_ms)}${a.valid ? '' : ' (invalid)'}`),
      el('span', { class: 'chip b' }, `B ${b.source === 'player' ? '' : b.driver + ' '}#${b.lap_number} · ${fmtLap(b.lap_ms)}${b.valid ? '' : ' (invalid)'}`),
      el('span', { class: 'big ' + (dnfText(b) || b.lap_ms > a.lap_ms ? 'slower' : 'faster') }, dnfText(b) ?? `B ${fmtDelta(b.lap_ms - a.lap_ms)} s`),
    ),
    sectorTable(a, b, estimated),
    isIdeal
      ? el('p', { class: 'muted hint' }, 'Lap A is your theoretical best: your fastest time through each mini-sector, stitched together from different laps.')
      : isSim ? el('p', { class: 'muted hint' }, 'Lap A is simulated: the fastest lap this car could do within the limits it has shown on your valid laps.')
      : el('a', { class: 'hint', href: `#/compare/ideal/${b.id}` }, 'Compare lap B with your theoretical best →'),
  );
  const mapBox = el('div', { class: 'cmp-map' });
  const mapLegend = el('div', { class: 'muted hint' },
    el('span', { style: 'color:#4cc38a' }, '■ '), 'B gaining  ',
    el('span', { style: 'color:#ff5c5c' }, '■ '), 'B losing  ·  ▪ start/finish  ·  hover to follow on the charts');
  const wheelsA = wheelEventsOnly(eventsOf(a as Lap & { events?: WheelEvent[] })), wheelsB = wheelEventsOnly(eventsOf(b as Lap & { events?: WheelEvent[] }));
  const offsP = Promise.all([lapOffs(a.id), lapOffs(b.id)]), offBox = el('div', {});
  const head = el('section', { class: 'cmp-head single' }, info);
  const chartBox = el('div', { class: 'charts' });
  const followBox = el('div', { class: 'follow' });
  const replayBox = el('div', {});
  const side = el('aside', { class: 'analysis-side' },
    replayBox,
    el('div', { class: 'chart-title' }, 'Track'), mapBox, mapLegend, wheelLegend(wheelsA, wheelsB), offBox,
    el('div', { class: 'chart-title', style: 'margin-top:10px' }, 'At the cursor — road scale'), followBox);
  const analysis = el('section', { class: 'analysis' }, chartBox, side);
  const edges = await edgesP;
  const racing = idealLayer(await idealP);
  mapLegend.append(racing.toggle);
  // The track's shared corner list (corners.ts), named where we know the track.
  const aiCorners = await cornersP;
  const corners = coach(ra, rb, dl, { edges, corners: aiCorners });
  const zoomTo = (from: number, to: number) => {
    const pad = (to - from) * 0.15;
    charts[0]?.setScale('x', { min: Math.max(0, from - pad), max: Math.min(len, to + pad) });
    chartBox.scrollIntoView({ behavior: 'smooth', block: 'start' });
  };
  const brakeLapName = (id: number) => { const l = laps.find((x) => x.id === id); return l ? `#${l.lap_number} · ${fmtLap(l.lap_ms)}` : `lap ${id}`; };
  const brakePts = brakePanel({
    a, b, len, corners: aiCorners, zoomTo,
    lapName: brakeLapName,
    redraw: () => { trackMap?.redraw(); follow?.redraw(); },
  });
  offBox.after(brakePts.legend);
  const vids = videoPanel(isIdeal || isSim ? null : a, b, ra.t, rb.t); // screen recordings (#247)
  const v3 = compare3d({ a, b, ra, rb, edges }); // 3D view following the cursor (#308)
  app.replaceChildren(top, head, vids.el, v3.el, analysis, sim ? simSection(sim, b, ideal?.ideal_ms ?? null, len, zoomTo, aiCorners) : el('span', {}), idealSection(ideal, b, len, zoomTo), coachSection(corners, a, b, zoomTo, ra, rb, edges, racing), rlTipsPanel({ combo: b, lapName: brakeLapName, zoomTo }), rlShadowPanel(b.id, zoomTo), brakePts.section, lapFundamentals(a, b), isIdeal || isSim ? el('span', {}) : setupSection(a, b, setupA, setupB));
  const follow = followView(followBox, ra, rb, dl, edges, racing.drawRoad);
  racing.onChange(() => { trackMap?.redraw(); follow.redraw(); });

  const width = () => chartBox.clientWidth;
  const x = g;
  const sync = uPlot.sync('laptrace');
  const mk = (title: string, height: number, series: uPlot.Series[], data: number[][], yOpts: uPlot.Scale = {}, yIncrs?: number[], card?: CardSpec) => {
    let cardDraw: (() => void) | null = null;
    const wrap = el('div', { class: 'chart' }, el('div', { class: 'chart-title' }, title));
    chartBox.append(wrap);
    const u = new uPlot(
      {
        width: width(),
        height,
        cursor: { sync: { key: sync.key, setSeries: true }, drag: { x: true, y: false } },
        legend: { show: false },
        scales: { x: { time: false }, y: yOpts },
        axes: [
          { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, values: (_u, v) => v.map((m) => `${(m / 1000).toFixed(m % 1000 ? 1 : 0)} km`) },
          { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, size: 56, ...(yIncrs ? { incrs: yIncrs, space: 12 } : {}) },
        ],
        series: [{}, ...series],
        hooks: {
          setCursor: [
            (self) => {
              cardDraw?.();
              // Any chart: uPlot's cursor sync does not fire this hook on the other charts.
              if (replay?.active) return; // the replay drives the panel and the cursors
              const idx = self.cursor.idx ?? null;
              if (idx != null || self.cursor.left == null || self.cursor.left < 0) {
                trackMap?.mark(idx);
                follow.set(idx);
                vids.at(idx);
                v3.at(idx);
              }
            },
          ],
          setScale: [
            (self, key) => {
              if (key !== 'x') return;
              const { min, max } = self.scales.x;
              for (const o of charts) if (o !== self && (o.scales.x.min !== min || o.scales.x.max !== max)) o.setScale('x', { min: min!, max: max! });
            },
          ],
        },
      },
      [x, ...data] as uPlot.AlignedData,
      wrap,
    );
    sync.sub(u);
    charts.push(u);
    if (card) cardDraw = attachCard(u, card);
  };
  const line = (label: string, stroke: string, extra: Partial<uPlot.Series> = {}): uPlot.Series => ({ label, stroke, width: 1.5, points: { show: false }, ...extra });

  mk('Time delta (s) — above zero: B behind A', 160, [line('Δ', '#e6e9ef', { fill: 'rgba(255,139,61,0.12)' })], [dl], {}, undefined,
    { labels: ['B − A'], colors: ['#e6e9ef'], fmt: (v) => `${v >= 0 ? '+' : '−'}${Math.abs(v).toFixed(2)} s` });
  mk('Speed (km/h)', 220, [line('A', A_COLOR), line('B', B_COLOR)], [ra.speed, rb.speed], {}, undefined, { labels: ['A', 'B'], colors: [A_COLOR, B_COLOR], fmt: (v) => `${Math.round(v)} km/h` });
  mk('Throttle (%)', 110, [line('A', A_COLOR), line('B', B_COLOR)], [pct(ra.gas), pct(rb.gas)], { range: [0, 100] }, undefined, { labels: ['A', 'B'], colors: [A_COLOR, B_COLOR], fmt: (v) => `${Math.round(v)}%` });
  mk('Brake (%)', 110, [line('A', A_COLOR), line('B', B_COLOR)], [pct(ra.brake), pct(rb.brake)], { range: [0, 100] }, undefined, { labels: ['A', 'B'], colors: [A_COLOR, B_COLOR], fmt: (v) => `${Math.round(v)}%` });
  mk('Steering', 120, [line('A', A_COLOR), line('B', B_COLOR)], [ra.steer, rb.steer], {}, undefined, { labels: ['A', 'B'], colors: [A_COLOR, B_COLOR], fmt: (v) => v.toFixed(2) });
  mk('Gear', 160, [line('A', A_COLOR, { paths: uPlot.paths.stepped!({ align: 1 }) }), line('B', B_COLOR, { paths: uPlot.paths.stepped!({ align: 1 }) })], [ra.gear, rb.gear],
    { range: [Math.min(...ra.gear, ...rb.gear) - 0.5, Math.max(...ra.gear, ...rb.gear) + 0.5] }, [1, 2], { labels: ['A', 'B'], colors: [A_COLOR, B_COLOR], fmt: (v) => String(Math.round(v)) });
  chartBox.append(el('p', { class: 'muted hint' }, 'Drag across any chart to zoom; double-click to reset.'));
  chartBox.append(motecPanel({ a, b, sa, sb, len, grid: g, addChart: (title, va, vb, fmt) => mk(title, 130, [line('A', A_COLOR), line('B', B_COLOR)], [va, vb] as number[][], {}, undefined, { labels: ['A', 'B'], colors: [A_COLOR, B_COLOR], fmt }) }));

  const onResize = () => {
    if (!location.hash.startsWith('#/compare')) return window.removeEventListener('resize', onResize);
    for (const c of charts) c.setSize({ width: width(), height: c.height });
  };
  window.addEventListener('resize', onResize);

  let mapHover: number | null = null;
  const [offsA, offsB] = await offsP;
  offBox.replaceWith(offLegend(offsA, offsB));
  // Lock-ups, wheelspin, off-tracks and brake points: on the track map and on the road-scale view.
  const markers = (ctx: CanvasRenderingContext2D, project: (x: number, z: number) => [number, number]) => {
    drawWheelMarkers(ctx, project, wheelsA, wheelsB);
    drawOffMarkers(ctx, project, offsA, offsB);
    brakePts.draw(ctx, project);
  };
  follow.overlay(markers);
  trackMap = drawTrackMap(mapBox, ra, lossRate(dl, g), (i) => {
    mapHover = i;
    if (replay?.active) return;
    follow.set(i);
    vids.at(i);
    v3.at(i);
    for (const c of charts) {
      if (i == null) c.setCursor({ left: -10, top: -10 });
      else c.setCursor({ left: c.valToPos(g[i], 'x'), top: 10 });
    }
    trackMap?.mark(i);
  }, rb, (ctx, project) => { racing.drawMap(ctx, project); markers(ctx, project); });

  // Ghost replay: both cars on lap A's clock, so the gap between them is real.
  const step = g[1] - g[0] || 2;
  const idxOf = (d: number) => Math.min(g.length - 1, Math.max(0, Math.round(d / step)));
  const r = createReplay({
    ta: ra.t,
    tb: rb.t,
    range: () => {
      const { min, max } = charts[0]?.scales.x ?? {};
      return [idxOf(min ?? 0), idxOf(max ?? len)];
    },
    onFrame: (f) => {
      if (!location.hash.startsWith('#/compare')) return r.destroy();
      trackMap?.cars(f.a, f.b);
      follow.cars(f.a, f.b, f.timeMs);
      vids.frame(f.timeMs);
      v3.frame(f);
      const d = at(g, f.a);
      for (const c of charts) c.setCursor({ left: c.valToPos(d, 'x'), top: 10 });
    },
    onStop: () => {
      vids.stop();
      trackMap?.mark(null);
      follow.set(null);
      for (const c of charts) c.setCursor({ left: -10, top: -10 });
    },
    fmtTime: fmtLap,
  });
  replay = r;
  replayBox.append(r.el);
  autoplay(r, idxOf);
  onReplayKey = () => {
    if (r.playing) return r.pause();
    // Hovering the charts or the map: start from that point; otherwise resume, or start at the zoom.
    const cur = charts[0]?.cursor;
    const fromCharts = chartBox.matches(':hover') && cur?.idx != null && (cur.left ?? -1) >= 0 ? cur.idx : null;
    const from = fromCharts ?? (mapBox.matches(':hover') ? mapHover : null);
    r.play(from ?? undefined);
  };
}

const pct = (v: number[]) => v.map((x) => x * 100);

/** Theoretical best for this car/track, and where lap B loses time against it. */
function idealSection(ideal: Ideal | null, b: Lap, len: number, zoomTo: (from: number, to: number) => void): HTMLElement {
  const box = el('section', { class: 'ideal' }, el('h3', {}, 'Theoretical best'));
  if (!ideal || ideal.ideal_ms == null || ideal.laps_used === 0) {
    box.append(el('p', { class: 'muted' }, 'Needs at least one valid lap of this car and track.'));
    return box;
  }
  const onTable = ideal.pb_ms != null ? ideal.pb_ms - ideal.ideal_ms : 0;
  box.append(
    el('div', { class: 'ideal-row' },
      stat('Ideal lap', fmtLap(ideal.ideal_ms), `best of ${ideal.segments.length} mini-sectors over ${ideal.laps_used} valid lap${ideal.laps_used === 1 ? '' : 's'}`),
      stat('Best sectors', ideal.best_sectors_ms != null ? fmtLap(ideal.best_sectors_ms) : '–', ideal.best_sectors.length ? ideal.best_sectors.map(fmtLap).join(' · ') : 'game sectors'),
      stat('Personal best', ideal.pb_ms != null ? fmtLap(ideal.pb_ms) : '–', onTable > 0 ? `${(onTable / 1000).toFixed(3)} s left on the table` : 'already ideal'),
      stat('This lap (B) vs ideal', fmtDelta(b.lap_ms - ideal.ideal_ms), `lap #${b.lap_number}`),
    ),
  );
  if (ideal.lap_segments.length === ideal.segments.length) {
    const losses = ideal.lap_segments.map((t, i) => t - ideal.segments[i].best_ms);
    const worst = Math.max(50, ...losses);
    const strip = el('div', { class: 'strip' });
    losses.forEach((loss, i) => {
      const seg = ideal.segments[i];
      const k = Math.min(1, loss / worst);
      const cell = el('div', {
        class: 'cell',
        style: `background: rgba(255, 92, 92, ${(0.12 + 0.88 * k).toFixed(2)})`,
        title: `${(seg.from_pos * len / 1000).toFixed(2)}–${(seg.to_pos * len / 1000).toFixed(2)} km: ${fmtDelta(loss)} s vs best (set on lap #${seg.lap_id})`,
      }, loss >= 50 ? `+${(loss / 1000).toFixed(2)}` : '');
      cell.onclick = () => zoomTo(seg.from_pos * len, seg.to_pos * len);
      strip.append(cell);
    });
    box.append(el('div', { class: 'muted hint' }, `Lap B against the best time through each mini-sector. Darker = more time lost; click one to zoom the charts there.`), strip);
  }
  return box;
}

/** What changed in the car between lap A and lap B. */
function setupSection(a: Lap, b: Lap, sa: LapSetup | null, sb: LapSetup | null): HTMLElement {
  const box = el('section', { class: 'setup' }, el('h3', {}, 'Setup'));
  const va = sa?.values, vb = sb?.values;
  if (!va && !vb) {
    box.append(el('p', { class: 'muted' }, 'No setup recorded for these laps (setup capture started 2026-11-29; it needs the laptrace CSP app).'));
    return box;
  }
  if (!va || !vb) {
    box.append(el('p', { class: 'muted' }, `No setup recorded for lap ${!va ? 'A' : 'B'}, so there is nothing to compare against.`));
    return box;
  }
  const inA = sa?.incar, inB = sb?.incar;
  if (inA && inB) box.append(inCarTable(inA, inB));
  const d = diffSetups(va, vb);
  if (d.changed.length === 0) {
    box.append(el('p', {}, `Same setup on both laps (${d.same} settings).`, a.car !== b.car ? ' (different cars)' : ''));
    return box;
  }
  const t = el('table', { class: 'sectors setup-diff' }, el('tr', {}, el('th', {}, 'Setting'), el('th', {}, 'A'), el('th', {}, 'B')));
  for (const c of d.changed) {
    t.append(el('tr', {}, el('td', {}, c.name), el('td', { class: 'num' }, c.a ?? '–'), el('td', { class: 'num changed' }, c.b ?? '–')));
  }
  box.append(t, el('p', { class: 'muted hint' }, `${d.changed.length} setting${d.changed.length === 1 ? '' : 's'} changed, ${d.same} the same. Values are AC's setup steps, as in the setup screen's saved file.`));
  return box;
}

function inCarTable(a: InCar, b: InCar): HTMLElement {
  const row = (name: string, va: string, vb: string) =>
    el('tr', {}, el('td', {}, name), el('td', { class: 'num' }, va), el('td', { class: 'num ' + (va !== vb ? 'changed' : '') }, vb));
  const lvl = (v: number, n: number) => (n > 0 ? `${v}/${n}` : '–');
  return el('table', { class: 'sectors setup-diff' },
    el('tr', {}, el('th', {}, 'In-car (end of lap)'), el('th', {}, 'A'), el('th', {}, 'B')),
    row('Brake bias', `${(a.brake_bias * 100).toFixed(1)}%`, `${(b.brake_bias * 100).toFixed(1)}%`),
    row('TC', lvl(a.tc, a.tc_modes), lvl(b.tc, b.tc_modes)),
    row('ABS', lvl(a.abs, a.abs_modes), lvl(b.abs, b.abs_modes)),
    row('Engine brake', lvl(a.engine_brake, a.engine_brake_count), lvl(b.engine_brake, b.engine_brake_count)),
  );
}

function stat(label: string, value: string, sub: string): HTMLElement {
  return el('div', { class: 'stat' }, el('div', { class: 'lbl' }, label), el('div', { class: 'v' }, value), el('div', { class: 'muted sub' }, sub));
}

/** The three corners costing B the most, with what to change. */
function coachSection(corners: Corner[], a: Lap, b: Lap, zoomTo: (from: number, to: number) => void, ra: Resampled, rb: Resampled, edges: TrackEdges | null, racing?: IdealLayer): HTMLElement {
  const aName = a.id === -1 ? 'your theoretical best' : a.id === SIM_ID ? 'the simulated lap' : a.source !== 'player' ? `${a.driver}'s lap #${a.lap_number}` : `lap A (#${a.lap_number})`;
  const box = el('section', { class: 'coach' }, el('h3', {}, 'Coach', el('span', { class: 'muted' }, ` — lap B (#${b.lap_number}) against ${aName}, corner by corner`)));
  if (a.id === b.id) {
    box.append(el('p', { class: 'muted' }, 'Pick two different laps to get coaching.'));
    return box;
  }
  if (corners.length === 0) {
    box.append(el('p', { class: 'muted' }, 'No corners found on the reference lap.'));
    return box;
  }
  const losing = corners.filter((c) => c.lossS > 0.05).sort((x, y) => y.lossS - x.lossS).slice(0, 3);
  const gaining = corners.filter((c) => c.lossS < -0.05).sort((x, y) => x.lossS - y.lossS).slice(0, 2);
  const total = losing.reduce((s, c) => s + c.lossS, 0);
  box.append(
    el('p', {}, losing.length
      ? `Biggest opportunities: ${losing.map(turnName).join(', ')}, worth ${total.toFixed(2)} s together.`
      : 'B is not losing meaningful time in any corner.'),
  );
  const cards = el('div', { class: 'cards' });
  const card = (c: Corner, kind: 'lose' | 'gain') => {
    const tips = kind === 'lose' ? c.tips : [];
    const e = el('div', { class: `card ${kind}` },
      el('div', { class: 'card-head' },
        el('span', { class: 'turn' }, turnName(c)),
        el('span', { class: 'muted' }, ` · ${c.dir === 'L' ? 'left' : c.dir === 'R' ? 'right' : ''} · ${(c.apexD / 1000).toFixed(2)} km`),
        el('span', { class: 'loss ' + (c.lossS > 0 ? 'slower' : 'faster') }, `${c.lossS > 0 ? 'loses' : 'gains'} ${Math.abs(c.lossS).toFixed(2)} s`)),
      el('div', { class: 'facts muted' },
        `Braking ${c.you.brakeAt != null ? 'at ' + Math.round(c.you.brakeAt) + ' m' : 'none (lift)'} (ref ${c.ref.brakeAt != null ? Math.round(c.ref.brakeAt) + ' m' : 'lift'}) · ` +
        `min ${Math.round(c.you.minSpeed)} km/h (ref ${Math.round(c.ref.minSpeed)}) · ` +
        `full throttle ${c.you.throttleAt != null ? Math.round(c.you.throttleAt) + ' m' : '–'} (ref ${c.ref.throttleAt != null ? Math.round(c.ref.throttleAt) + ' m' : '–'})`),
      techniqueFacts(c),
      racing?.apexFacts(c, ra, rb) ?? '',
      cornerWheels(c.startD, c.endD, ra.d[ra.d.length - 1] || 1, wheelEventsOnly(eventsOf(a as Lap & { events?: WheelEvent[] })), wheelEventsOnly(eventsOf(b as Lap & { events?: WheelEvent[] }))),
      cornerBalance(c.startD, c.endD, ra.d[ra.d.length - 1] || 1, a.id, b.id),
      kind === 'lose'
        ? el('ul', {}, ...(tips.length ? tips.slice(0, 3) : ['The pedal inputs match the reference closely here; the difference is probably your line or steering. Compare the steering trace.']).map((t) => el('li', {}, t)))
        : el('p', { class: 'muted' }, 'B is quicker here; keep doing what you did.'),
      trailPanel(c, ra, rb),
    );
    e.onclick = () => zoomTo(c.startD, c.endD);
    return el('div', { class: `card-row ${kind}` }, e, cornerView(c, ra, rb, edges, racing));
  };
  cards.append(...losing.map((c) => card(c, 'lose')), ...gaining.map((c) => card(c, 'gain')));
  box.append(cards, el('p', { class: 'muted hint' }, 'Corner views: the real road from the game\'s AI line, about an inch wide; you drive up the screen. Lap A blue, lap B orange; ringed dots = braking points. Wheel or +/− to zoom, drag to pan. Dashed lines: lap A\'s turn-in, apex and exit. Click the text of a corner to zoom the charts to it. Turn numbers are the track\'s one corner list, shared by every card and the engineer: from the game\'s AI line, else the line you have driven, else your fastest lap\'s speed trace; named where the track is known.'));
  return box;
}

function turnName(c: Corner): string {
  return c.name ?? `Turn ${c.n}`;
}

/** Line across the road and technique, B with A in brackets. */
function techniqueFacts(c: Corner): HTMLElement {
  const box = el('div', { class: 'facts muted coach-tech' });
  const l = c.line;
  if (l) {
    const out = (p: typeof l.apex, who: 'ref' | 'you') => (p.width - (who === 'ref' ? p.refInside : p.youInside)).toFixed(1);
    box.append(el('div', {},
      `Line: turn-in ${out(l.turnIn, 'you')} m from the outside (ref ${out(l.turnIn, 'ref')}) · ` +
      `apex ${l.apex.youInside.toFixed(1)} m from the inside (ref ${l.apex.refInside.toFixed(1)}) · ` +
      `exit ${out(l.exit, 'you')} m from the outside (ref ${out(l.exit, 'ref')}) · road ${l.apex.width.toFixed(1)} m`));
  }
  const y = c.you, r = c.ref;
  if (y.trailM != null && r.trailM != null) {
    box.append(el('div', {},
      `Trail braking ${Math.round(y.trailM)} m (ref ${Math.round(r.trailM ?? 0)}) · ` +
      `steering corrections ${y.corrections ?? 0} (ref ${r.corrections ?? 0}) · ` +
      `throttle lifts on exit ${y.throttleLifts ?? 0} (ref ${r.throttleLifts ?? 0})`));
  }
  return box;
}

function sectorTable(a: Lap, b: Lap, estimated: Set<string>): HTMLElement {
  const n = Math.max(a.sector_ms.length, b.sector_ms.length);
  if (n < 2) return el('p', { class: 'muted' }, 'Sector times unavailable for one of these laps.');
  const t = el('table', { class: 'sectors' });
  t.append(el('tr', {}, el('th', {}, ''), ...Array.from({ length: n }, (_, i) => el('th', {}, `S${i + 1}`)), el('th', {}, 'Lap')));
  const row = (name: string, cls: string, l: Lap) => {
    const est = estimated.has(cls) ? '≈ ' : '';
    return el('tr', {}, el('td', { class: `chip ${cls}` }, name), ...Array.from({ length: n }, (_, i) => el('td', { class: 'num' }, l.sector_ms[i] != null ? est + fmtLap(l.sector_ms[i]) : '–')), el('td', { class: 'num' }, fmtLap(l.lap_ms)));
  };
  t.append(row('A', 'a', a), row('B', 'b', b));
  t.append(
    el('tr', {}, el('td', {}, 'B − A'),
      ...Array.from({ length: n }, (_, i) => {
        const d = (b.sector_ms[i] ?? NaN) - (a.sector_ms[i] ?? NaN);
        return el('td', { class: 'num ' + (d > 0 ? 'slower' : 'faster') }, Number.isFinite(d) ? fmtDelta(d) : '–');
      }),
      el('td', { class: 'num ' + (b.lap_ms > a.lap_ms ? 'slower' : 'faster') }, fmtDelta(b.lap_ms - a.lap_ms))),
  );
  if (estimated.size) {
    return el('div', {}, t, el('p', { class: 'muted hint' }, '≈ AC reports no sector splits on a session\'s first lap; these are placed from the other lap\'s sector lines.'));
  }
  return t;
}

// Start routing only after every module-level declaration above exists.
window.addEventListener('hashchange', route);
route();
mountBackground();
mountNav();
mountPalette(document.querySelector<HTMLElement>('header.top .nav-right')); // #223 Cmd/Ctrl-K
mountWhatsNew();
startVersionWarnings();
firstRunRedirect(); // a fresh install opens #/firstrun (#256)
