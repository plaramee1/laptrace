// 3D replay (#308): the scene, shared by the replay page and the compare page.
// Road ribbon, the main car and an optional ghost car, four cameras (chase,
// top, trackside, free orbit), the racing line coloured by speed or by the
// delta to the ghost, where the two lines diverge, and brake/throttle markers.
//
// It renders on demand: a frame is drawn only when the time, the camera or
// the size changed (or a camera is still easing), so a paused view on a phone
// costs nothing. The pixel ratio steps down when playback drops under 45 fps.

import {
  AmbientLight, BoxGeometry, BufferAttribute, BufferGeometry, Color, CylinderGeometry, DirectionalLight, DoubleSide, Fog,
  Group, HemisphereLight, InstancedMesh, Material, Matrix4, Mesh, MeshBasicMaterial, MeshLambertMaterial,
  PCFShadowMap, PerspectiveCamera, PlaneGeometry, Scene, SRGBColorSpace, Texture, Vector3, WebGLRenderer,
} from 'three';
import { blobShadow, carModel } from './car3d';
import { HORIZON, nearest, roadUVs, SUN_DIR, world, type CornerIn } from './replay3dworld';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import type { TrackEdges } from './cornerview';
import {
  deltaAlong, distAt, ghostPointAt, interp, lineGap, lossColor, lossRateAlong, mapOnto, pedalMarkers, speedColor, speedRange,
  spotFor, stations, tracksideSpots, tvFov, type Spot,
} from './replay3dghost';
import { attitude, edgesFromPath, fmtT, gearLabel, ribbon, RIDE_HEIGHT, stateAt, type Attitude, type CarState, type Pose } from './replay3dpose';
import './replay3d.css';
import './replay3dscene.css';

export type Cam = 'chase' | 'top' | 'tv' | 'orbit';
export const CAMS: [Cam, string][] = [['chase', 'Chase'], ['top', 'Top'], ['tv', 'Trackside'], ['orbit', 'Orbit']];
export type LineMode = 'speed' | 'delta' | 'off';

export interface SceneLap {
  pose: Pose;
  /** CSS colour of the car. */
  color: string;
  label: string;
}

export interface SceneOpts {
  main: SceneLap;
  ghost?: SceneLap | null;
  edges: TrackEdges | null;
  /** Smaller HUD and controls (compare page). */
  compact?: boolean;
  /** The track's corners (lap fractions), for the kerbs; empty = found from the road's bends. */
  corners?: CornerIn[];
  /** Race number on the main car's livery. */
  number?: string;
}

export type Quality = 'high' | 'low';
const QKEY = 'laptrace.replay3d.quality';

export interface View3d {
  /** The stage (canvas + HUD) and the controls row. */
  readonly stage: HTMLElement;
  readonly controls: HTMLElement;
  readonly mainAtt: Attitude;
  /** Ghost samples' distance along the main path, or null without a ghost. */
  readonly ghostDist: Float32Array | null;
  /** Put the main car at its lap time `tMain` and the ghost at `tGhost` (each in its own lap's clock). */
  set(tMain: number, tGhost: number | null): void;
  setCam(c: Cam): void;
  readonly cam: Cam;
  /** Rendered frames per second over the last second (0 while idle). */
  fps(): number;
  destroy(): void;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function hud(compact: boolean, ghost: SceneLap | null | undefined) {
  const time = el('span', { class: 'r3-time' });
  const speed = el('span', { class: 'r3-speed' });
  const gear = el('span', { class: 'r3-gear' });
  const gas = el('i', {}), brake = el('i', {});
  const delta = el('span', { class: 'r3-delta' });
  const fps = el('span', { class: 'r3-fps' });
  const box = el('div', { class: 'r3-hud' + (compact ? ' compact' : '') },
    time, speed, gear,
    el('span', { class: 'r3-bar brake', title: 'Brake' }, brake),
    el('span', { class: 'r3-bar gas', title: 'Throttle' }, gas),
    ...(ghost ? [delta] : []),
    fps);
  return {
    box,
    set(s: CarState, t: number, d: number | null, gap: number | null, f: number) {
      time.textContent = fmtT(t);
      speed.textContent = `${Math.round(s.speed)} km/h`;
      gear.textContent = gearLabel(s.gear);
      gas.style.height = `${Math.round(Math.max(0, Math.min(1, s.gas)) * 100)}%`;
      brake.style.height = `${Math.round(Math.max(0, Math.min(1, s.brake)) * 100)}%`;
      if (d != null) {
        delta.textContent = `${d >= 0 ? '+' : '−'}${Math.abs(d).toFixed(2)} s` + (gap != null && Math.abs(gap) >= 1 ? ` · ${Math.abs(gap).toFixed(1)} m ${gap > 0 ? 'left' : 'right'}` : '');
        delta.className = 'r3-delta ' + (d > 0.005 ? 'loss' : d < -0.005 ? 'gain' : '');
        delta.title = 'Time to the ghost here (+ = behind it), and how far its line is to your left or right';
      }
      fps.textContent = f ? `${Math.round(f)} fps` : '';
    },
  };
}

/** Lines further apart than this count as diverging, metres. */
const DIVERGE_M = 1.0;
/** Line overlay strip widths, metres. */
const MAIN_W = 0.7;
const GHOST_W = 0.45;

const tmp = new Color();

/** A flat strip along `pts` (x, y, z) `w` metres wide with per-point colours. */
function strip(pts: number[][], cols: number[][] | null, w: number): BufferGeometry {
  const n = pts.length;
  const pos = new Float32Array(n * 6);
  const col = cols ? new Float32Array(n * 6) : null;
  for (let i = 0; i < n; i++) {
    const a = pts[Math.max(0, i - 1)], b = pts[Math.min(n - 1, i + 1)];
    const fx = b[0] - a[0], fz = b[2] - a[2], h = Math.hypot(fx, fz) || 1;
    const lx = (fz / h) * (w / 2), lz = (-fx / h) * (w / 2);
    const [x, y, z] = pts[i];
    pos.set([x + lx, y, z + lz, x - lx, y, z - lz], i * 6);
    if (col && cols) {
      // The colours are sRGB; three.js wants vertex colours linear.
      const c = tmp.setRGB(cols[i][0], cols[i][1], cols[i][2], SRGBColorSpace);
      col.set([c.r, c.g, c.b, c.r, c.g, c.b], i * 6);
    }
  }
  const idx = new Uint32Array(Math.max(0, n - 1) * 6);
  for (let i = 0; i < n - 1; i++) {
    const a = i * 2, b = a + 2;
    idx.set([a, a + 1, b, a + 1, b + 1, b], i * 6);
  }
  const g = new BufferGeometry();
  g.setAttribute('position', new BufferAttribute(pos, 3));
  if (col) g.setAttribute('color', new BufferAttribute(col, 3));
  g.setIndex(new BufferAttribute(idx, 1));
  return g;
}

/** Overlay material: drawn over the road without z-fighting. */
const overlayMat = (o: ConstructorParameters<typeof MeshBasicMaterial>[0], over = 2) =>
  new MeshBasicMaterial({ side: DoubleSide, polygonOffset: true, polygonOffsetFactor: -over, polygonOffsetUnits: -over, ...o });

export function createView(o: SceneOpts): View3d {
  const main = o.main.pose;
  const att = attitude(main);
  const ghost = o.ghost && o.ghost.pose.n > 1 ? o.ghost : null;
  const gAtt = ghost ? attitude(ghost.pose) : null;
  const gd = ghost ? mapOnto(main, att.dist, ghost.pose) : null;
  const delta = ghost && gd ? deltaAlong(main, att, ghost.pose, gd) : null;
  const loss = delta ? lossRateAlong(delta, att.dist) : null;
  const gap = ghost && gd ? lineGap(main, att, ghost.pose, gd) : null;
  const e = o.edges && o.edges.center.length > 3 ? o.edges : edgesFromPath(main);
  const road = ribbon(e.left, e.right, e.center, main);
  const compact = !!o.compact;
  const small = () => Math.min(window.innerWidth, window.innerHeight) < 600;

  // ---- DOM
  const stage = el('div', { class: 'r3-stage' + (compact ? ' compact' : '') });
  const h = hud(compact, ghost);
  stage.append(h.box);
  const legend = ghost
    ? el('div', { class: 'r3-legend' },
      el('span', {}, el('i', { style: `background:${o.main.color}` }), o.main.label),
      el('span', {}, el('i', { style: `background:${ghost.color};opacity:.6` }), ghost.label))
    : null;
  if (legend) stage.append(legend);
  const camBtns = CAMS.map(([c, label]) => el('button', { class: 'btn ghost sm', type: 'button', 'data-cam': c, title: `${label} camera (C)` }, label) as HTMLButtonElement);
  const lineSel = el('select', { 'aria-label': 'Racing line', title: 'Racing line colour' }) as HTMLSelectElement;
  for (const [v, l] of [['speed', 'Line: speed'], ...(ghost ? [['delta', 'Line: gain/loss']] : []), ['off', 'Line: off']] as [LineMode, string][]) lineSel.append(el('option', { value: v }, l));
  if (ghost) lineSel.value = 'delta';
  const pedalsBox = el('input', { type: 'checkbox', checked: '' }) as HTMLInputElement;
  const pedals = el('label', { class: 'r3-check', title: 'Where the brakes go on (red) and the throttle is back to full (green)' }, pedalsBox, 'Pedals');
  const qualSel = el('select', { 'aria-label': 'Quality', title: 'Low: no sun shadows, for slower phones' }) as HTMLSelectElement;
  qualSel.append(el('option', { value: 'high' }, 'Quality: high'), el('option', { value: 'low' }, 'Quality: low'));
  const controls = el('div', { class: 'r3-tools' }, el('span', { class: 'r3-cams' }, ...camBtns), lineSel, pedals, qualSel);

  // ---- renderer
  const lowEnd = small() || matchMedia('(pointer: coarse)').matches;
  const renderer = new WebGLRenderer({ antialias: !lowEnd, powerPreference: 'high-performance' });
  let ratio = Math.min(window.devicePixelRatio || 1, lowEnd ? 1.5 : 2);
  renderer.setPixelRatio(ratio);
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = PCFShadowMap;
  stage.prepend(renderer.domElement);
  const scene = new Scene();
  const sky = new Color(HORIZON);
  scene.background = sky;

  // ---- world: corners (lap fractions) → centre-line points through the main lap's distance
  const totalD = att.dist[main.n - 1] || 1;
  const toIdx = (f: number) => {
    const want = (((f % 1) + 1) % 1) * totalD;
    let lo = 0, hi = main.n - 1;
    while (hi - lo > 1) { const m = (lo + hi) >> 1; if (att.dist[m] <= want) lo = m; else hi = m; }
    return nearest(road.center, main.x[lo], main.z[lo]);
  };
  const w = world(road, o.corners ?? [], toIdx);
  scene.add(w.group, w.sky);
  const fog = new Fog(sky, 300, w.fogFar);
  scene.fog = fog;
  scene.add(new HemisphereLight(0xdfeaff, 0x3d4a32, 1.0), new AmbientLight(0xffffff, 0.2));
  const sun = new DirectionalLight(0xfff4e0, 1.9);
  sun.shadow.mapSize.set(lowEnd ? 1024 : 2048, lowEnd ? 1024 : 2048);
  const sc = sun.shadow.camera;
  sc.left = sc.bottom = -14;
  sc.right = sc.top = 14;
  sc.near = 1;
  sc.far = 120;
  sun.shadow.bias = -0.0004;
  sun.shadow.normalBias = 0.03;
  sun.shadow.radius = 3;
  scene.add(sun, sun.target);

  w.grassTex.repeat.set(20000 / 28, 20000 / 28);
  const ground = new Mesh(new PlaneGeometry(20000, 20000), new MeshLambertMaterial({ color: 0xffffff, map: w.grassTex }));
  ground.rotation.x = -Math.PI / 2;
  ground.position.set(road.center[0]?.[0] ?? 0, road.minY - 0.6, road.center[0]?.[2] ?? 0);
  ground.receiveShadow = true;
  scene.add(ground);

  const roadGeo = new BufferGeometry();
  roadGeo.setAttribute('position', new BufferAttribute(road.positions, 3));
  roadGeo.setAttribute('uv', new BufferAttribute(roadUVs(road, 14), 2));
  roadGeo.setIndex(new BufferAttribute(road.index, 1));
  roadGeo.computeVertexNormals();
  const roadMesh = new Mesh(roadGeo, new MeshLambertMaterial({ color: 0xffffff, map: w.roadTex, side: DoubleSide }));
  roadMesh.receiveShadow = true;
  scene.add(roadMesh);
  {
    const s = stateAt(main, att, main.t[0]);
    const bar = new Mesh(new BoxGeometry(16, 0.05, 0.8), new MeshLambertMaterial({ color: 0xffffff }));
    bar.position.set(s.x, s.y - RIDE_HEIGHT + 0.02, s.z);
    bar.rotation.y = s.yaw;
    scene.add(bar);
  }

  // ---- overlays: the racing line, the ghost's line, where they diverge, pedal markers
  const lift = 0.06 - RIDE_HEIGHT; // just above the road
  const st = stations(att.dist, 1.5);
  const mainPts = st.map((i) => [main.x[i], main.y[i] + lift, main.z[i]]);
  const [lo, hi] = speedRange(main.speed);
  const speedCols = st.map((i) => speedColor(main.speed[i], lo, hi));
  const lossCols = loss ? st.map((i) => lossColor(loss[i])) : null;
  const gst = ghost ? stations(attitude(ghost.pose).dist, 1.5) : [];
  const ghostPts = ghost ? gst.map((i) => [ghost.pose.x[i], ghost.pose.y[i] + lift + 0.01, ghost.pose.z[i]]) : [];
  // The strips widen in a zoomed-out top view, or a 0.7 m line would vanish; rebuilt per width step.
  let lineGeo = { speed: strip(mainPts, speedCols, MAIN_W), delta: lossCols ? strip(mainPts, lossCols, MAIN_W) : null };
  const lineMesh = new Mesh(lineGeo.speed, overlayMat({ vertexColors: true }, 4)); // over the ghost's line
  scene.add(lineMesh);
  const faint = new Mesh(strip(mainPts, null, 0.25), overlayMat({ color: 0xf2d64b, transparent: true, opacity: 0.6 }));
  scene.add(faint);
  const overlay = new Group();
  scene.add(overlay);
  const ghostLine = ghost ? new Mesh(strip(ghostPts, null, GHOST_W), overlayMat({ color: new Color(ghost.color), transparent: true, opacity: 0.75 })) : null;
  if (ghostLine) overlay.add(ghostLine);
  let widthScale = 1;
  const setNear = (n: number) => {
    if (Math.abs(camera.near - n) < 1e-3) return;
    camera.near = n;
    camera.updateProjectionMatrix();
  };
  const setWidth = (k: number) => {
    if (k === widthScale) return;
    widthScale = k;
    lineGeo.speed.dispose();
    lineGeo.delta?.dispose();
    lineGeo = { speed: strip(mainPts, speedCols, MAIN_W * k), delta: lossCols ? strip(mainPts, lossCols, MAIN_W * k) : null };
    lineMesh.geometry = mode === 'delta' && lineGeo.delta ? lineGeo.delta : lineGeo.speed;
    faint.geometry.dispose();
    faint.geometry = strip(mainPts, null, 0.25 * k);
    if (ghostLine) {
      ghostLine.geometry.dispose();
      ghostLine.geometry = strip(ghostPts, null, GHOST_W * k);
    }
  };
  if (ghost && gd && gap) {
    const gp = ghost.pose;
    // Where the lines are more than DIVERGE_M apart: an amber band between them.
    const pos: number[] = [];
    for (let k = 0; k < st.length - 1; k++) {
      const i = st[k], j = st[k + 1];
      if (Math.abs(gap[i]) < DIVERGE_M || Math.abs(gap[j]) < DIVERGE_M) continue;
      const gi = ghostPointAt(gp, gd, att.dist[i]), gj = ghostPointAt(gp, gd, att.dist[j]);
      const a = [main.x[i], main.y[i] + lift, main.z[i]], b = [main.x[j], main.y[j] + lift, main.z[j]];
      const ga = [gi[0], gi[1] + lift, gi[2]], gb = [gj[0], gj[1] + lift, gj[2]];
      pos.push(...a, ...ga, ...b, ...ga, ...gb, ...b);
    }
    if (pos.length) {
      const g = new BufferGeometry();
      g.setAttribute('position', new BufferAttribute(new Float32Array(pos), 3));
      overlay.add(new Mesh(g, overlayMat({ color: 0xffb020, transparent: true, opacity: 0.35, depthWrite: false })));
    }
  }
  const markers = new Group();
  scene.add(markers);
  {
    const post = new CylinderGeometry(0.12, 0.12, 1.8, 6);
    post.translate(0, 0.9, 0);
    const flag = new BoxGeometry(0.06, 0.45, 0.7);
    flag.translate(0, 1.55, 0.35);
    const m4 = new Matrix4();
    const add = (p: Pose, a: Attitude, color: number, ghostly: boolean) => {
      const ms = pedalMarkers(p);
      for (const kind of ['brake', 'throttle'] as const) {
        const list = ms.filter((m) => m.kind === kind);
        if (!list.length) continue;
        const mat = new MeshLambertMaterial({ color: kind === 'brake' ? 0xff4d4d : 0x3ecf7a, ...(ghostly ? { transparent: true, opacity: 0.45 } : {}) });
        const flagMat = new MeshLambertMaterial({ color, ...(ghostly ? { transparent: true, opacity: 0.45 } : {}) });
        const pm = new InstancedMesh(post, mat, list.length), fm = new InstancedMesh(flag, flagMat, list.length);
        list.forEach((m, k) => {
          m4.makeRotationY(a.yaw[m.i]);
          m4.setPosition(p.x[m.i], p.y[m.i] - RIDE_HEIGHT, p.z[m.i]);
          pm.setMatrixAt(k, m4);
          fm.setMatrixAt(k, m4);
        });
        markers.add(pm, fm);
      }
    };
    add(main, att, new Color(o.main.color).getHex(), false);
    if (ghost && gAtt) add(ghost.pose, gAtt, new Color(ghost.color).getHex(), true);
  }

  let mode: LineMode = lineSel.value as LineMode;
  const applyLine = () => {
    mode = lineSel.value as LineMode;
    lineMesh.visible = mode !== 'off';
    faint.visible = mode === 'off';
    lineMesh.geometry = mode === 'delta' && lineGeo.delta ? lineGeo.delta : lineGeo.speed;
    overlay.visible = mode !== 'off';
    dirty = true;
  };
  lineSel.addEventListener('change', applyLine);
  pedalsBox.addEventListener('change', () => { markers.visible = pedalsBox.checked; dirty = true; });

  const car3 = carModel({ color: o.main.color, number: o.number ?? '27' });
  const car = car3.group;
  const blob = blobShadow(0.55);
  car.add(blob);
  scene.add(car);
  const ghost3 = ghost ? carModel({ color: ghost.color, ghost: true }) : null;
  const ghostCar = ghost3?.group ?? null;
  if (ghostCar) { ghostCar.add(blobShadow(0.25)); scene.add(ghostCar); }
  const gGhostAtt = ghost ? gAtt : null;

  let quality: Quality = 'high';
  const setQuality = (q: Quality) => {
    quality = q;
    qualSel.value = q;
    sun.castShadow = q === 'high';
    car3.setShadow(q === 'high');
    blob.visible = q === 'low';
    dirty = true;
  };
  let storedQ: string | null = null;
  try { storedQ = localStorage.getItem(QKEY); } catch { /* private mode */ }
  qualSel.addEventListener('change', () => {
    setQuality(qualSel.value as Quality);
    try { localStorage.setItem(QKEY, quality); } catch { /* private mode */ }
  });

  // ---- cameras
  const camera = new PerspectiveCamera(60, 16 / 9, 0.3, Math.max(6000, w.camFar));
  const spots: Spot[] = tracksideSpots(main, att);
  let cam: Cam = 'chase';
  let zoom = 1;
  let spot = -1;
  let orbit: OrbitControls | null = null;
  const eye = new Vector3(), look = new Vector3(), want = new Vector3(), lastCar = new Vector3();
  let snap = true, dirty = true;

  const setCam = (c: Cam) => {
    cam = c;
    zoom = 1;
    snap = true;
    dirty = true;
    spot = -1;
    for (const b of camBtns) b.classList.toggle('on', b.dataset.cam === c);
    if (c === 'orbit' && !orbit) {
      orbit = new OrbitControls(camera, renderer.domElement);
      orbit.enableDamping = true;
      orbit.maxPolarAngle = Math.PI * 0.495;
      orbit.minDistance = 4;
      orbit.maxDistance = 900;
      orbit.target.copy(lastCar);
      orbit.addEventListener('change', () => { dirty = true; });
    } else if (c !== 'orbit' && orbit) {
      orbit.dispose();
      orbit = null;
      renderer.domElement.style.touchAction = '';
    }
    if (c === 'orbit') {
      // Start from just behind and above the car.
      const fx = Math.sin(st0.yaw), fz = Math.cos(st0.yaw);
      camera.position.set(lastCar.x - fx * 14, lastCar.y + 7, lastCar.z - fz * 14);
      camera.up.set(0, 1, 0);
      camera.fov = 60;
      camera.updateProjectionMatrix();
    }
  };
  camBtns.forEach((b) => b.addEventListener('click', () => { b.blur(); setCam(b.dataset.cam as Cam); }));
  const onWheel = (ev: WheelEvent) => {
    if (cam === 'orbit') return;
    ev.preventDefault();
    zoom = Math.max(0.3, Math.min(cam === 'top' ? 25 : 8, zoom * Math.exp(ev.deltaY * 0.001)));
    dirty = true;
  };
  renderer.domElement.addEventListener('wheel', onWheel, { passive: false });

  const resize = () => {
    const w = stage.clientWidth, hgt = stage.clientHeight;
    if (!w || !hgt) return;
    renderer.setSize(w, hgt, false);
    camera.aspect = w / hgt;
    camera.updateProjectionMatrix();
    dirty = true;
  };
  const ro = new ResizeObserver(resize);
  ro.observe(stage);

  // ---- state
  let tMain = main.t[0], tGhost: number | null = ghost ? ghost.pose.t[0] : null;
  let st0: CarState = stateAt(main, att, tMain);
  lastCar.set(st0.x, st0.y, st0.z);
  let frames = 0, fpsT = 0, fps = 0, last = 0, slow = 0;
  let destroyed = false;

  const frame = (now: number) => {
    if (destroyed) return;
    const dt = last ? Math.min(0.1, (now - last) / 1000) : 0;
    last = now;
    if (orbit && orbit.update()) dirty = true;
    if (!dirty) { fps = 0; frames = 0; fpsT = now; return; }
    dirty = false;
    frames++;
    if (now - fpsT >= 1000) {
      fps = (frames * 1000) / (now - fpsT);
      frames = 0;
      fpsT = now;
      // Continuous playback under 45 fps for 2 s: fewer pixels.
      if (fps > 5 && fps < 45 && ++slow >= 2 && ratio > 1) {
        ratio = Math.max(1, ratio - 0.25);
        renderer.setPixelRatio(ratio);
        resize();
        slow = 0;
      } else if (fps >= 45) slow = 0;
    }
    const s = st0;
    car.position.set(s.x, s.y, s.z);
    car.rotation.set(-s.pitch, s.yaw, s.roll);
    car3.update(distAt(main, att, tMain), s.steer, s.brake);
    if (ghostCar && ghost3 && ghost && gGhostAtt && tGhost != null) {
      const g = stateAt(ghost.pose, gGhostAtt, tGhost);
      ghostCar.position.set(g.x, g.y, g.z);
      ghostCar.rotation.set(-g.pitch, g.yaw, g.roll);
      ghost3.update(distAt(ghost.pose, gGhostAtt, tGhost), g.steer, g.brake);
    }
    // the sun's shadow box follows the car
    sun.target.position.set(s.x, s.y, s.z);
    sun.position.set(s.x + SUN_DIR.x * 60, s.y + SUN_DIR.y * 60, s.z + SUN_DIR.z * 60);
    const fx = Math.sin(s.yaw), fz = Math.cos(s.yaw);
    const carPos = new Vector3(s.x, s.y, s.z);
    if (cam === 'chase') {
      want.set(s.x - fx * 7.5 * zoom, s.y + 2.4 * zoom, s.z - fz * 7.5 * zoom);
      camera.up.set(0, 1, 0);
      // Ease toward the spot behind the car so a kerb strike does not shake the picture.
      eye.lerp(want, snap ? 1 : 1 - Math.exp(-dt * 8));
      if (eye.distanceToSquared(want) > 1e-3) dirty = true;
      look.set(s.x + fx * 6, s.y + 0.6, s.z + fz * 6);
      camera.position.copy(eye);
      camera.lookAt(look);
      if (camera.fov !== 60) { camera.fov = 60; camera.updateProjectionMatrix(); }
    } else if (cam === 'top') {
      // Straight down, oriented like the 2D maps (+z down the screen).
      camera.position.set(s.x, s.y + 90 * zoom, s.z + 0.01);
      setNear(Math.max(0.3, 90 * zoom * 0.25)); // depth precision for the overlays from high up
      scene.fog = zoom > 4 ? null : fog; // from high up the fog would hide the whole track
      setWidth(Math.min(16, Math.max(1, 2 ** Math.round(Math.log2((90 * zoom) / 45)))));
      camera.up.set(0, 0, -1);
      camera.lookAt(carPos);
      if (camera.fov !== 60) { camera.fov = 60; camera.updateProjectionMatrix(); }
    } else if (cam === 'tv') {
      const k = spotFor(spots, distAt(main, att, tMain));
      if (k !== spot) spot = k;
      const p = spots[spot];
      if (p) {
        camera.position.set(p.x, p.y, p.z);
        camera.up.set(0, 1, 0);
        camera.lookAt(s.x, s.y + 0.3, s.z);
        const fov = tvFov(Math.hypot(p.x - s.x, p.y - s.y, p.z - s.z)) * zoom;
        if (Math.abs(camera.fov - fov) > 0.01) { camera.fov = Math.min(80, fov); camera.updateProjectionMatrix(); }
      }
    } else if (orbit) {
      // Free orbit around the car: the target (and the camera with it) follows the car.
      const d = carPos.clone().sub(lastCar);
      camera.position.add(d);
      orbit.target.add(d);
      orbit.update();
    }
    if (cam !== 'top') { setWidth(1); scene.fog = fog; setNear(0.3); }
    w.sky.position.copy(camera.position);
    w.sky.scale.setScalar(camera.far * 0.9);
    lastCar.copy(carPos);
    snap = false;
    const dMain = delta ? interp(main.t, delta, tMain) : null;
    const gp = gap ? interp(main.t, gap, tMain) : null;
    h.set(s, tMain - main.t[0], dMain, gp, fps);
    renderer.render(scene, camera);
  };

  applyLine();
  setQuality(storedQ === 'low' || storedQ === 'high' ? storedQ : 'high');
  setCam('chase');
  resize();
  renderer.setAnimationLoop(frame);

  const view: View3d = {
    stage,
    controls,
    mainAtt: att,
    ghostDist: gd,
    get cam() { return cam; },
    set(tm, tg) {
      if (tm === tMain && tg === tGhost) return;
      tMain = tm;
      tGhost = tg;
      st0 = stateAt(main, att, tm);
      dirty = true;
    },
    setCam,
    fps: () => fps,
    destroy() {
      if (destroyed) return;
      destroyed = true;
      renderer.setAnimationLoop(null);
      ro.disconnect();
      orbit?.dispose();
      renderer.domElement.removeEventListener('wheel', onWheel);
      const mats = new Set<Material>();
      scene.traverse((x) => {
        const m = x as Mesh;
        m.geometry?.dispose();
        const mat = m.material;
        if (Array.isArray(mat)) mat.forEach((y) => mats.add(y));
        else if (mat) mats.add(mat);
      });
      lineGeo.speed.dispose();
      lineGeo.delta?.dispose();
      car3.dispose();
      ghost3?.dispose();
      const texs = new Set<Texture>([w.roadTex, w.grassTex]);
      mats.forEach((m) => { const t = (m as MeshBasicMaterial).map; if (t) texs.add(t); m.dispose(); });
      texs.forEach((t) => t.dispose());
      renderer.dispose();
    },
  };
  return view;
}
