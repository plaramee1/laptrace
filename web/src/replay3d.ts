// 3D replay (#308 step 1): any recorded lap rebuilt in 3D from its samples.
// The track is a ribbon between the AI line's edges (or the driven road's,
// /api/track-edges) at the lap's own height; the car is a simple model placed
// and turned by the lap's position, heading and slope. Play/pause, scrub,
// slow motion, a chase and a top camera.
//
// Loaded lazily from main.ts (`#/replay3d/<lap id>`), so three.js is its own
// chunk and the main bundle does not grow. The maths is in replay3dpose.ts.

import {
  AmbientLight, BoxGeometry, BufferAttribute, BufferGeometry, Color, CylinderGeometry, DirectionalLight, DoubleSide, Fog,
  Group, HemisphereLight, Line, LineBasicMaterial, Mesh, MeshLambertMaterial, PerspectiveCamera, PlaneGeometry, Scene,
  Vector3, WebGLRenderer,
} from 'three';
import { fmtLap, listLaps, pretty, type Lap } from './api';
import { previousHash } from './nav';
import { pageHead } from './pagehead';
import type { TrackEdges } from './cornerview';
import { attitude, edgesFromPath, fmtT, gearLabel, parsePose, ribbon, stateAt, type CarState, type Pose } from './replay3dpose';
import './replay3d.css';

const SPEEDS = [0.1, 0.25, 0.5, 1, 2] as const;
type Cam = 'chase' | 'top';

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function fetchPose(id: number): Promise<Pose> {
  const r = await fetch(`/api/laps/${id}/pose`);
  if (!r.ok) throw new Error(r.status === 404 ? 'That lap no longer exists.' : `pose: HTTP ${r.status}`);
  return parsePose(await r.arrayBuffer());
}

async function fetchEdges(l: Lap): Promise<TrackEdges | null> {
  const q = `game=${encodeURIComponent(l.game)}&track=${encodeURIComponent(l.track)}&layout=${encodeURIComponent(l.layout)}`;
  try {
    const r = await fetch(`/api/track-edges?${q}`);
    return r.ok ? ((await r.json()) as TrackEdges) : null;
  } catch {
    return null;
  }
}

/** A plain car: body, cabin, four wheels; nose toward local +z, local +x = driver's left. */
function carModel(): Group {
  const g = new Group();
  const paint = new MeshLambertMaterial({ color: 0x4c9aff });
  const dark = new MeshLambertMaterial({ color: 0x1b1f27 });
  const glass = new MeshLambertMaterial({ color: 0x9fc4ff, transparent: true, opacity: 0.55 });
  const body = new Mesh(new BoxGeometry(1.85, 0.5, 4.3), paint);
  body.position.y = 0.05;
  const cabin = new Mesh(new BoxGeometry(1.5, 0.42, 1.9), glass);
  cabin.position.set(0, 0.5, -0.25);
  const wing = new Mesh(new BoxGeometry(1.7, 0.06, 0.35), dark);
  wing.position.set(0, 0.55, -2.0);
  g.add(body, cabin, wing);
  const wheel = new CylinderGeometry(0.33, 0.33, 0.28, 18);
  wheel.rotateZ(Math.PI / 2);
  for (const [x, z] of [[0.86, 1.35], [-0.86, 1.35], [0.86, -1.35], [-0.86, -1.35]]) {
    const w = new Mesh(wheel, dark);
    w.position.set(x, -0.02, z);
    g.add(w);
  }
  return g;
}

function hud(): { box: HTMLElement; set(s: CarState, t: number, fps: number): void } {
  const time = el('span', { class: 'r3-time' });
  const speed = el('span', { class: 'r3-speed' });
  const gear = el('span', { class: 'r3-gear' });
  const gas = el('i', {}), brake = el('i', {});
  const fps = el('span', { class: 'r3-fps' });
  const box = el('div', { class: 'r3-hud' },
    time, speed, gear,
    el('span', { class: 'r3-bar brake', title: 'Brake' }, brake),
    el('span', { class: 'r3-bar gas', title: 'Throttle' }, gas),
    fps);
  return {
    box,
    set(s, t, f) {
      time.textContent = fmtT(t);
      speed.textContent = `${Math.round(s.speed)} km/h`;
      gear.textContent = gearLabel(s.gear);
      gas.style.height = `${Math.round(Math.max(0, Math.min(1, s.gas)) * 100)}%`;
      brake.style.height = `${Math.round(Math.max(0, Math.min(1, s.brake)) * 100)}%`;
      fps.textContent = f ? `${Math.round(f)} fps` : '';
    },
  };
}

export async function showReplay3d(app: HTMLElement, id: number) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading lap…'));
  let lap: Lap | undefined, pose: Pose;
  try {
    const [laps, p] = await Promise.all([listLaps(2000), fetchPose(id)]);
    lap = laps.find((l) => l.id === id);
    pose = p;
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `${e instanceof Error ? e.message : e}`), el('a', { href: '#/laps' }, 'Back to laps'));
    return;
  }
  if (!lap || pose.n < 2) {
    app.replaceChildren(el('p', { class: 'error' }, lap ? 'This lap has no position samples.' : 'That lap no longer exists.'), el('a', { href: '#/laps' }, 'Back to laps'));
    return;
  }
  const hash = location.hash;
  const edges = await fetchEdges(lap);
  if (location.hash !== hash) return;
  const att = attitude(pose);
  const e = edges && edges.center.length > 3 ? edges : edgesFromPath(pose);
  const road = ribbon(e.left, e.right, e.center, pose);

  // ---- page
  const head = pageHead({
    crumbs: previousHash().startsWith('#/compare/')
      ? [{ label: 'Laps', href: '#/laps' }, { label: 'Compare', href: previousHash() }, { label: '3D replay' }]
      : [{ label: 'Laps', href: '#/laps' }, { label: '3D replay' }],
    title: `${pretty(lap.track)}${lap.layout ? ' · ' + pretty(lap.layout) : ''}`,
    sub: `${pretty(lap.car)} · ${fmtLap(lap.lap_ms)}${lap.source === 'player' ? '' : ' · ' + lap.driver}${lap.valid ? '' : ' (invalid)'}`,
  });
  const stage = el('div', { class: 'r3-stage' });
  const h = hud();
  stage.append(h.box);
  const t0 = pose.t[0], t1 = pose.t[pose.n - 1];
  const play = el('button', { class: 'btn', type: 'button' }, 'Play') as HTMLButtonElement;
  const scrub = el('input', { type: 'range', min: String(t0), max: String(t1), step: '10', value: String(t0), class: 'r3-scrub', 'aria-label': 'Lap time' }) as HTMLInputElement;
  const rate = el('select', { 'aria-label': 'Speed' }) as HTMLSelectElement;
  for (const s of SPEEDS) rate.append(el('option', { value: String(s), ...(s === 1 ? { selected: '' } : {}) }, `${s}×`));
  const camBtns = (['chase', 'top'] as Cam[]).map((c) => el('button', { class: 'btn ghost', type: 'button', 'data-cam': c }, c === 'chase' ? 'Chase' : 'Top') as HTMLButtonElement);
  const note = edges?.center.length
    ? edges.approx ? 'Road from your driven laps.' : 'Road from the AI line.'
    : 'No track edges: road drawn around this lap.';
  const bar = el('div', { class: 'r3-bar-row' }, play, scrub, rate, el('span', { class: 'r3-cams' }, ...camBtns));
  app.replaceChildren(head, stage, bar, el('p', { class: 'muted hint' }, `${note} Space play/pause · ←/→ 2 s · C camera · wheel zoom. Roll and dive are estimated from the g-forces.`));

  // ---- scene
  const renderer = new WebGLRenderer({ antialias: true, powerPreference: 'high-performance' });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  stage.prepend(renderer.domElement);
  const scene = new Scene();
  const sky = new Color(0x9db7d4);
  scene.background = sky;
  scene.fog = new Fog(sky, 250, 1400);
  scene.add(new HemisphereLight(0xdfeaff, 0x3d4a32, 1.1), new AmbientLight(0xffffff, 0.25));
  const sun = new DirectionalLight(0xffffff, 1.4);
  sun.position.set(300, 600, 200);
  scene.add(sun);

  const ground = new Mesh(new PlaneGeometry(20000, 20000), new MeshLambertMaterial({ color: 0x55673f }));
  ground.rotation.x = -Math.PI / 2;
  ground.position.set(road.center[0]?.[0] ?? 0, road.minY - 0.6, road.center[0]?.[2] ?? 0);
  scene.add(ground);

  const roadGeo = new BufferGeometry();
  roadGeo.setAttribute('position', new BufferAttribute(road.positions, 3));
  roadGeo.setIndex(new BufferAttribute(road.index, 1));
  roadGeo.computeVertexNormals();
  scene.add(new Mesh(roadGeo, new MeshLambertMaterial({ color: 0x45474d, side: DoubleSide })));
  // White edge lines, a little above the asphalt.
  const edgeMat = new LineBasicMaterial({ color: 0xeeeeee });
  for (const side of [0, 1]) {
    const n = road.positions.length / 6, pts = new Float32Array((n + (road.closed ? 1 : 0)) * 3);
    for (let i = 0; i < pts.length / 3; i++) {
      const k = (i % n) * 6 + side * 3;
      pts.set([road.positions[k], road.positions[k + 1] + 0.04, road.positions[k + 2]], i * 3);
    }
    const g = new BufferGeometry();
    g.setAttribute('position', new BufferAttribute(pts, 3));
    scene.add(new Line(g, edgeMat));
  }
  // Start/finish: a white bar across the road where the lap starts.
  {
    const s = stateAt(pose, att, t0);
    const bar3 = new Mesh(new BoxGeometry(16, 0.05, 0.8), new MeshLambertMaterial({ color: 0xffffff }));
    bar3.position.set(s.x, s.y - 0.33, s.z);
    bar3.rotation.y = s.yaw;
    scene.add(bar3);
  }
  // The lap's own line, thin and faint, just above the road.
  {
    const g = new BufferGeometry();
    const pts = new Float32Array(pose.n * 3);
    for (let i = 0; i < pose.n; i++) pts.set([pose.x[i], pose.y[i] - 0.3, pose.z[i]], i * 3);
    g.setAttribute('position', new BufferAttribute(pts, 3));
    scene.add(new Line(g, new LineBasicMaterial({ color: 0xf2d64b, transparent: true, opacity: 0.6 })));
  }
  const car = carModel();
  car.rotation.order = 'YXZ';
  scene.add(car);

  const camera = new PerspectiveCamera(60, 16 / 9, 0.3, 6000);
  let cam: Cam = 'chase';
  let zoom = 1;
  const eye = new Vector3(), look = new Vector3(), want = new Vector3();
  let snap = true;

  const setCam = (c: Cam) => {
    cam = c;
    zoom = 1;
    snap = true;
    for (const b of camBtns) b.classList.toggle('on', b.dataset.cam === c);
  };
  setCam('chase');
  camBtns.forEach((b) => b.addEventListener('click', () => setCam(b.dataset.cam as Cam)));

  // ---- clock
  let t = t0, playing = false, last = 0;
  let frames = 0, fpsT = 0, fps = 0;
  const setPlaying = (on: boolean) => {
    playing = on;
    if (on && t >= t1) t = t0;
    play.textContent = on ? 'Pause' : 'Play';
  };
  play.addEventListener('click', () => setPlaying(!playing));
  scrub.addEventListener('input', () => { t = Number(scrub.value); snap = true; });
  const onKey = (ev: KeyboardEvent) => {
    const tg = ev.target as HTMLElement | null;
    if (tg && (tg.tagName === 'INPUT' && tg !== scrub || tg.tagName === 'TEXTAREA' || tg.tagName === 'SELECT')) return;
    if (ev.code === 'Space') { ev.preventDefault(); setPlaying(!playing); }
    else if (ev.code === 'ArrowLeft' || ev.code === 'ArrowRight') {
      ev.preventDefault();
      t = Math.max(t0, Math.min(t1, t + (ev.code === 'ArrowLeft' ? -2000 : 2000)));
      snap = true;
    } else if (ev.code === 'KeyC') setCam(cam === 'chase' ? 'top' : 'chase');
  };
  window.addEventListener('keydown', onKey);
  const onWheel = (ev: WheelEvent) => {
    ev.preventDefault();
    zoom = Math.max(0.3, Math.min(8, zoom * Math.exp(ev.deltaY * 0.001)));
  };
  renderer.domElement.addEventListener('wheel', onWheel, { passive: false });

  const resize = () => {
    const w = stage.clientWidth, hgt = stage.clientHeight;
    if (!w || !hgt) return;
    renderer.setSize(w, hgt, false);
    camera.aspect = w / hgt;
    camera.updateProjectionMatrix();
  };
  const ro = new ResizeObserver(resize);
  ro.observe(stage);
  resize();

  const cleanup = () => {
    renderer.setAnimationLoop(null);
    ro.disconnect();
    window.removeEventListener('keydown', onKey);
    scene.traverse((o) => {
      const m = o as Mesh;
      m.geometry?.dispose();
      const mat = m.material;
      if (Array.isArray(mat)) mat.forEach((x) => x.dispose());
      else mat?.dispose();
    });
    renderer.dispose();
  };

  renderer.setAnimationLoop((now: number) => {
    if (!renderer.domElement.isConnected || location.hash !== hash) return cleanup();
    const dt = last ? Math.min(0.1, (now - last) / 1000) : 0;
    last = now;
    frames++;
    if (now - fpsT >= 1000) { fps = (frames * 1000) / (now - fpsT); frames = 0; fpsT = now; }
    if (playing) {
      t += dt * 1000 * Number(rate.value);
      if (t >= t1) { t = t1; setPlaying(false); }
      scrub.value = String(t);
    }
    const s = stateAt(pose, att, t);
    car.position.set(s.x, s.y, s.z);
    car.rotation.set(-s.pitch, s.yaw, s.roll);
    const fx = Math.sin(s.yaw), fz = Math.cos(s.yaw);
    if (cam === 'chase') {
      want.set(s.x - fx * 7.5 * zoom, s.y + 2.4 * zoom, s.z - fz * 7.5 * zoom);
      camera.up.set(0, 1, 0);
      // Ease toward the spot behind the car so a kerb strike does not shake the picture.
      eye.lerp(want, snap ? 1 : 1 - Math.exp(-dt * 8));
      look.set(s.x + fx * 6, s.y + 0.6, s.z + fz * 6);
    } else {
      // Straight down, oriented like the 2D maps (+z down the screen).
      eye.set(s.x, s.y + 90 * zoom, s.z + 0.01);
      camera.up.set(0, 0, -1);
      look.set(s.x, s.y, s.z);
    }
    snap = false;
    camera.position.copy(eye);
    camera.lookAt(look);
    h.set(s, t - t0, fps);
    renderer.render(scene, camera);
  });
}
