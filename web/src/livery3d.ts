// Livery editor, the 3D side (docs/livery-editor.md): the car from its kn5
// (meshes the server sends), its paint texture a live canvas, and a GPU pass
// that paints stripes and bands in the car's own space straight into the
// texture: each paint triangle is drawn at its UV position and coloured by
// where it is on the car, so a stripe runs on across the bonnet, roof and
// boot even though those are separate islands in the texture.
//
// Loaded lazily with the livery page, sharing three.js's chunk with the 3D
// replay. It renders on demand: only when the camera moved or the paint
// changed.

import {
  AmbientLight, BufferAttribute, BufferGeometry, CanvasTexture, Color, CustomBlending, DirectionalLight, DoubleSide, Group, HemisphereLight, LinearFilter, Mesh,
  MaxEquation, MeshBasicMaterial, MeshStandardMaterial, PerspectiveCamera, Raycaster, RepeatWrapping, RingGeometry, Scene, ShaderMaterial, SRGBColorSpace, Vector2, Vector3,
  Texture, WebGLRenderer, WebGLRenderTarget, type Material,
} from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { bounds, orient, paintParts, PATTERNS, rgb, type Fill, type Layer, type MeshPart } from './liverymodel';
import { decalExt, type DecalFrame } from './liverydecal';
import { baseFillFrame } from './liveryfill';

export type View = 'home' | 'side' | 'other' | 'top' | 'front';

/** A point on the car under the pointer and the surface's normal there (car space). */
export interface CarHit { p: [number, number, number]; n: [number, number, number] }

export interface Livery3d {
  stage: HTMLElement;
  /** The paint canvas changed: upload it on the next frame. */
  paintChanged(): void;
  /** A projected layer's pixels at w x h, rows from the top (texture v = 0). */
  project(l: Layer, w: number, h: number): Uint8ClampedArray;
  /** A decal painted through the car from its plane (liverydecal.ts), its picture `img`; `twin`: also from a second frame (a mirrored pair). */
  projectDecal(l: Layer, f: DecalFrame, img: HTMLCanvasElement, w: number, h: number, twin?: { l: Layer; f: DecalFrame }): Uint8ClampedArray;
  /** The base's gradient or pattern painted in the car's space (liveryfill.ts baseFillAt). */
  projectFill(f: Fill, w: number, h: number): Uint8ClampedArray;
  /** Brush mode: the car stops turning and the pointer paints (radius in metres for the cursor), or null to turn it again. */
  setBrush(r: number | null): void;
  /** Point the camera: three-quarters (home), either side, the top or the front. */
  look(v: View): void;
  /** Brush strokes: down, each move, up (hit null when off the car). */
  onBrush: ((phase: 'down' | 'move' | 'up', hit: CarHit | null) => void) | null;
  /** Which texels the paint's triangles cover (alpha 255), w x h. */
  coverage(w: number, h: number): Uint8ClampedArray;
  /** The finish for the 3D look: a canvas whose G is roughness and B metalness (null: plain). */
  setFinish(c: HTMLCanvasElement | null): void;
  /** The paint's detail texture, multiplied in as AC does (liverydetail.ts); null: none. */
  setDetail(d: { img: HTMLImageElement; mult: number; weight: HTMLCanvasElement } | null): void;
  /** A tap on the car: where it hit in the paint texture. */
  onTap: ((at: { u: number; v: number; rot: number | null; flip: boolean }) => void) | null;
  /** The car from three-quarters front at w x h, as a JPEG. */
  preview(w: number, h: number): Promise<Blob>;
  fps(): number;
  dispose(): void;
}

/** Plain colours for the parts that are not the paint, by texture name. */
function partMaterial(tex: string | null): Material {
  const t = (tex ?? '').toLowerCase();
  const m = (color: number, rough = 0.6, metal = 0, extra: Partial<MeshStandardMaterial> = {}) =>
    Object.assign(new MeshStandardMaterial({ color, roughness: rough, metalness: metal, side: DoubleSide }), extra);
  if (/glass|window|windscreen/.test(t)) return m(0x0b1016, 0.1, 0, { transparent: true, opacity: 0.45, depthWrite: false });
  if (/tyre|tire|gomma|rubber/.test(t)) return m(0x141414, 0.9);
  if (/rim|wheel|spoke/.test(t)) return m(0x9aa1ab, 0.35, 0.8);
  if (/light|lamp/.test(t)) return m(0xd8dde4, 0.15, 0.3);
  if (/disc|brake|caliper/.test(t)) return m(0x555a61, 0.5, 0.6);
  if (/int_|interior|cockpit|seat|belt/.test(t)) return m(0x1d2026, 0.85);
  return m(0x2a2e35, 0.7);
}

const PROJ_VERT = `
varying vec3 vPos;
varying vec3 vNrm;
void main() {
  vPos = position;
  vNrm = normal;
  gl_Position = vec4(uv.x * 2.0 - 1.0, uv.y * 2.0 - 1.0, 0.0, 1.0);
}`;

// kind 0: stripes across x, over the top; kind 1: side band by height.
// Mirrors stripeAt / onTop / bandAt in liverymodel.ts. Kind 2: a decal from
// its plane, decalAt in liverydecal.ts line for line. Kind 3: coverage.
const PROJ_FRAG = `
uniform int kind;
uniform vec3 color;
uniform float count, width, gap, offset, y0, y1, ymin, ymax, side;
uniform vec3 da, dn, mu, mv;
uniform float aspect, rot, dw, dh, ext, flip, depth;
uniform sampler2D decal;
uniform int ftype, fstops, fpat;
uniform vec3 fc0, fc1, fc2, fdir, fcen, fhalf;
uniform float fscale;
varying vec3 vPos;
varying vec3 vNrm;
float edge(float d) { float w = max(fwidth(d), 1e-5); return clamp(0.5 - d / w, 0.0, 1.0); }
vec3 ramp(float t) {
  t = clamp(t, 0.0, 1.0);
  if (fstops < 3) return mix(fc0, fc1, t);
  return t < 0.5 ? mix(fc0, fc1, t * 2.0) : mix(fc1, fc2, t * 2.0 - 1.0);
}
// patternAt in liveryfill.ts, with smoothed edges
float pattern(vec2 q) {
  vec2 w = max(fwidth(q), vec2(1e-5));
  if (fpat == 0) {
    vec2 i = 2.0 * (abs(fract((q - 0.5 * w) * 0.5) - 0.5) - abs(fract((q + 0.5 * w) * 0.5) - 0.5)) / w;
    return 0.5 - 0.5 * i.x * i.y;
  }
  if (fpat == 1) {
    vec2 r = vec2(1.0, 1.7320508), h = r * 0.5;
    vec2 a = mod(q, r) - h, b = mod(q - h, r) - h;
    vec2 g = abs(dot(a, a) < dot(b, b) ? a : b);
    float e = max(dot(g, vec2(0.5, 0.8660254)), g.x);
    return 1.0 - smoothstep(0.05 - w.x, 0.05 + w.x, 0.5 - e);
  }
  if (fpat == 2) {
    vec2 c = floor(q * 2.0), f = fract(q * 2.0);
    float o = mod(c.x + c.y, 2.0);
    float across = o > 0.5 ? f.y : f.x, along = o > 0.5 ? f.x : f.y;
    return pow(sin(3.14159265 * across), 0.6) * (0.7 + 0.3 * cos(6.2831853 * (along - 0.5)));
  }
  float d = 0.5 - abs(fract(q.x) - 0.5);
  return 1.0 - smoothstep(0.06 - w.x, 0.06 + w.x, d);
}
void main() {
  vec3 n = normalize(vNrm);
  float a = 0.0;
  if (kind == 3) { gl_FragColor = vec4(1.0); return; }
  if (kind == 4) {
    vec3 c;
    vec3 d = vPos - fcen;
    if (ftype == 0) c = ramp(dot(d, fdir) / max(2.0 * dot(abs(fdir), fhalf), 1e-3) + 0.5);
    else if (ftype == 1) c = ramp(length(d / fhalf));
    else {
      vec3 an = abs(n);
      vec2 q = an.x >= an.y && an.x >= an.z ? vPos.zy : (an.y >= an.z ? vPos.xz : vPos.xy);
      c = mix(fc0, fc1, pattern(q / fscale));
    }
    gl_FragColor = vec4(c, 1.0);
    return;
  }
  if (kind == 2) {
    vec3 d = vPos - da;
    float dx = dot(mu, d) * aspect, dy = dot(mv, d);
    float c = cos(-rot), s = sin(-rot);
    float lx = (dx * c - dy * s) / aspect, ly = dx * s + dy * c;
    float u = (flip > 0.5 ? -lx : lx) / (dw * ext) + 0.5, v = ly / (dh * ext) + 0.5;
    if (u < 0.0 || u > 1.0 || v < 0.0 || v > 1.0) discard;
    float k = smoothstep(0.2, 0.45, dot(n, dn)) * (1.0 - smoothstep(depth * 0.8, depth, abs(dot(d, dn))));
    vec4 t = texture2D(decal, vec2(u, v));
    if (t.a * k <= 0.0) discard;
    gl_FragColor = vec4(t.rgb / max(t.a, 1e-4), t.a * k);
    return;
  }
  if (kind == 0) {
    float total = count * width + (count - 1.0) * gap;
    float t = vPos.x - offset + total * 0.5;
    float k = clamp(floor(t / (width + gap)), 0.0, count - 1.0);
    float c = k * (width + gap) + width * 0.5;
    a = edge(abs(t - c) - width * 0.5) * (1.0 - smoothstep(0.62, 0.72, abs(n.x)));
  } else {
    float hn = (vPos.y - ymin) / max(ymax - ymin, 1e-3);
    float facing = smoothstep(0.3, 0.4, abs(n.x));
    if (side != 0.0 && sign(n.x) != sign(side)) facing = 0.0;
    a = edge(max(y0 - hn, hn - y1) * (ymax - ymin)) * facing;
  }
  gl_FragColor = vec4(color, a);
}`;

export function createLivery3d(parts: MeshPart[], texture: string, paint: HTMLCanvasElement): Livery3d {
  const stage = document.createElement('div');
  stage.className = 'lv-3d';
  const renderer = new WebGLRenderer({ antialias: true, preserveDrawingBuffer: false });
  renderer.setPixelRatio(Math.min(2, window.devicePixelRatio || 1));
  renderer.outputColorSpace = SRGBColorSpace;
  stage.append(renderer.domElement);

  const scene = new Scene();
  scene.background = new Color(0x161b22);
  scene.add(new HemisphereLight(0xdfe8ff, 0x30302a, 1.4), new AmbientLight(0xffffff, 0.35));
  const sun = new DirectionalLight(0xffffff, 2.2);
  sun.position.set(4, 8, 6);
  const fill = new DirectionalLight(0xbcd2ff, 0.8);
  fill.position.set(-5, 3, -6);
  scene.add(sun, fill);

  const tex = new CanvasTexture(paint);
  tex.flipY = false; // kn5 UVs are top-down, like the canvas
  tex.wrapS = tex.wrapT = RepeatWrapping; // and may sit outside 0..1, as in the game
  tex.colorSpace = SRGBColorSpace;
  tex.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
  const paintMat = new MeshStandardMaterial({ map: tex, roughness: 0.32, metalness: 0.05, side: DoubleSide });
  // AC's detail: colour = paint * mix(detail, 1, paint alpha), the detail tiled `mult` times (liverydetail.ts)
  const det = { ltDetail: { value: null as Texture | null }, ltWeight: { value: null as Texture | null }, ltMult: { value: 1 } };
  paintMat.onBeforeCompile = (sh) => {
    Object.assign(sh.uniforms, det);
    sh.fragmentShader = sh.fragmentShader
      .replace('void main() {', 'uniform sampler2D ltDetail;\nuniform sampler2D ltWeight;\nuniform float ltMult;\nvoid main() {')
      .replace('#include <map_fragment>', `#include <map_fragment>
#ifdef LT_DETAIL
  diffuseColor.rgb *= mix(vec3(1.0), texture2D(ltDetail, vMapUv * ltMult).rgb, texture2D(ltWeight, vMapUv).r);
#endif`);
  };

  // drawn as the kn5 has it: mirroring x would also mirror the decals' text
  const car = new Group();
  const paintSet = new Set(paintParts(parts, texture));
  const geoms: BufferGeometry[] = [];
  const paintMeshes: Mesh[] = [];
  const mats = new Map<string, Material>();
  for (const p of parts) {
    const g = new BufferGeometry();
    g.setAttribute('position', new BufferAttribute(p.pos, 3));
    g.setAttribute('normal', new BufferAttribute(p.nrm, 3));
    g.setAttribute('uv', new BufferAttribute(p.uv, 2));
    g.setIndex(new BufferAttribute(p.idx, 1));
    geoms.push(g);
    const isPaint = paintSet.has(p);
    let mat: Material = paintMat;
    if (!isPaint) {
      const k = p.texture ?? '';
      if (!mats.has(k)) mats.set(k, partMaterial(p.texture));
      mat = mats.get(k)!;
    }
    const mesh = new Mesh(g, mat);
    if (isPaint) paintMeshes.push(mesh);
    car.add(mesh);
  }
  scene.add(car);

  const [bx, by, bz] = bounds(parts);
  const centre = new Vector3((bx[0] + bx[1]) / 2, (by[0] + by[1]) / 2, (bz[0] + bz[1]) / 2);
  const size = Math.max(bx[1] - bx[0], by[1] - by[0], bz[1] - bz[0], 1);
  const camera = new PerspectiveCamera(35, 16 / 9, size / 50, size * 30);
  const home = () => {
    camera.position.set(centre.x + size * 0.9, centre.y + size * 0.42, centre.z + size * 1.05);
    camera.lookAt(centre);
  };
  home();
  const orbit = new OrbitControls(camera, renderer.domElement);
  orbit.target.copy(centre);
  orbit.enableDamping = true;
  orbit.minDistance = size * 0.4;
  orbit.maxDistance = size * 5;
  let dirty = true;
  orbit.addEventListener('change', () => { dirty = true; });

  // ---- the projection pass: paint triangles drawn at their UVs
  const projScene = new Scene();
  const projMat = new ShaderMaterial({
    vertexShader: PROJ_VERT, fragmentShader: PROJ_FRAG, side: DoubleSide, depthTest: false, depthWrite: false,
    // several meshes can share texels (an outer and an inner panel): keep the most covered, never overwrite
    blending: CustomBlending, blendEquation: MaxEquation, blendEquationAlpha: MaxEquation,
    uniforms: {
      kind: { value: 0 }, color: { value: new Color() }, count: { value: 1 }, width: { value: 0.2 }, gap: { value: 0 }, offset: { value: 0 },
      y0: { value: 0 }, y1: { value: 1 }, ymin: { value: by[0] }, ymax: { value: by[1] }, side: { value: 0 },
      da: { value: new Vector3() }, dn: { value: new Vector3() }, mu: { value: new Vector3() }, mv: { value: new Vector3() },
      aspect: { value: 1 }, rot: { value: 0 }, dw: { value: 1 }, dh: { value: 1 }, ext: { value: 1 }, flip: { value: 0 }, depth: { value: 0.1 },
      decal: { value: null },
      ftype: { value: 0 }, fstops: { value: 2 }, fpat: { value: 0 }, fc0: { value: new Vector3() }, fc1: { value: new Vector3() }, fc2: { value: new Vector3() },
      fdir: { value: new Vector3() }, fcen: { value: new Vector3() }, fhalf: { value: new Vector3(1, 1, 1) }, fscale: { value: 0.08 },
    },
  });
  for (const m of paintMeshes) {
    const pm = new Mesh(m.geometry, projMat);
    pm.frustumCulled = false; // the shader places triangles by UV: the camera's frustum means nothing here
    projScene.add(pm);
  }
  const projCam = new PerspectiveCamera(); // unused by the shader, required by render()
  let rt: WebGLRenderTarget | null = null;

  /** Run the projection pass with its uniforms set (once per `draws`, each setting its own), read back w x h. */
  const pass = (w: number, h: number, draws: Array<() => void> = [() => {}]): Uint8ClampedArray => {
    if (!rt || rt.width !== w || rt.height !== h) {
      rt?.dispose();
      rt = new WebGLRenderTarget(w, h);
    }
    const prevColor = renderer.getClearColor(new Color()), prevAlpha = renderer.getClearAlpha();
    renderer.setRenderTarget(rt);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    // several draws add up in one target: render() must not clear between them
    const autoClear = renderer.autoClear;
    renderer.autoClear = false;
    for (const set of draws) { set(); renderer.render(projScene, projCam); }
    renderer.autoClear = autoClear;
    const buf = new Uint8Array(w * h * 4);
    renderer.readRenderTargetPixels(rt, 0, 0, w, h, buf);
    renderer.setRenderTarget(null);
    renderer.setClearColor(prevColor, prevAlpha);
    // clip y = 2v - 1 puts v = 0 on row 0 of the read-back: already top-down
    return new Uint8ClampedArray(buf.buffer);
  };

  const projectDecal = (l: Layer, f: DecalFrame, img: HTMLCanvasElement, w: number, h: number, twin?: { l: Layer; f: DecalFrame }): Uint8ClampedArray => {
    const u = projMat.uniforms;
    u.kind.value = 2;
    const frame = (l: Layer, f: DecalFrame) => () => {
      (u.da.value as Vector3).set(...f.a);
      (u.dn.value as Vector3).set(...f.n);
      (u.mu.value as Vector3).set(...f.mu);
      (u.mv.value as Vector3).set(...f.mv);
      u.aspect.value = w / h;
      u.rot.value = (l.rot * Math.PI) / 180;
      u.dw.value = l.w;
      u.dh.value = l.h;
      u.ext.value = decalExt(l);
      u.flip.value = l.flip ? 1 : 0;
      u.depth.value = f.depth;
    };
    const t = new CanvasTexture(img);
    t.flipY = false;
    t.premultiplyAlpha = true; // filter premultiplied: no dark fringe; the shader divides it back out
    t.generateMipmaps = false;
    t.minFilter = LinearFilter;
    u.decal.value = t;
    // both into one target: the max blend keeps the more covered where they meet
    const out = pass(w, h, [...(twin ? [frame(twin.l, twin.f)] : []), frame(l, f)]);
    t.dispose();
    u.decal.value = null;
    return out;
  };

  const projectFill = (f: Fill, w: number, h: number): Uint8ClampedArray => {
    const u = projMat.uniforms;
    u.kind.value = 4;
    u.ftype.value = f.type === 'linear' ? 0 : f.type === 'radial' ? 1 : 2;
    u.fstops.value = Math.min(3, f.colors.length);
    u.fpat.value = Math.max(0, PATTERNS.indexOf(f.pattern ?? 'chequer'));
    [u.fc0, u.fc1, u.fc2].forEach((x, i) => (x.value as Vector3).set(...rgb(f.colors[Math.min(i, f.colors.length - 1)] ?? '#000000')));
    const fr = baseFillFrame(f, bounds(paintParts(parts, texture)));
    (u.fdir.value as Vector3).set(...fr.dir);
    (u.fcen.value as Vector3).set(...fr.cen);
    (u.fhalf.value as Vector3).set(...fr.half);
    u.fscale.value = Math.max(0.005, f.scale || 0.08);
    return pass(w, h);
  };

  const coverage = (w: number, h: number) => {
    projMat.uniforms.kind.value = 3;
    return pass(w, h);
  };

  const project = (l: Layer, w: number, h: number): Uint8ClampedArray => {
    const u = projMat.uniforms;
    u.kind.value = l.kind === 'stripes' ? 0 : 1;
    const [r, g, b] = rgb(l.color);
    (u.color.value as Color).setRGB(r, g, b); // raw sRGB values: the canvas is sRGB
    u.count.value = Math.max(1, Math.round(l.count ?? 1));
    u.width.value = l.width ?? 0.2;
    u.gap.value = l.gap ?? 0;
    u.offset.value = l.offset ?? 0;
    u.y0.value = l.y0 ?? 0;
    u.y1.value = l.y1 ?? 1;
    u.side.value = l.side ?? 0;
    return pass(w, h);
  };

  let finTex: CanvasTexture | null = null;
  const setFinish = (c: HTMLCanvasElement | null) => {
    finTex?.dispose();
    finTex = null;
    if (c) {
      finTex = new CanvasTexture(c);
      finTex.flipY = false;
      finTex.wrapS = finTex.wrapT = RepeatWrapping;
    }
    paintMat.roughnessMap = paintMat.metalnessMap = finTex;
    paintMat.roughness = c ? 1 : 0.32;
    paintMat.metalness = c ? 1 : 0.05;
    paintMat.needsUpdate = true;
    dirty = true;
  };

  const setDetail: Livery3d['setDetail'] = (d) => {
    det.ltDetail.value?.dispose();
    det.ltWeight.value?.dispose();
    det.ltDetail.value = det.ltWeight.value = null;
    if (d) {
      const t = new Texture(d.img);
      t.flipY = false;
      t.wrapS = t.wrapT = RepeatWrapping;
      t.colorSpace = SRGBColorSpace;
      t.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
      t.needsUpdate = true;
      const w = new CanvasTexture(d.weight);
      w.flipY = false;
      w.wrapS = w.wrapT = RepeatWrapping;
      det.ltDetail.value = t;
      det.ltWeight.value = w;
      det.ltMult.value = d.mult;
    }
    const on = !!d;
    if (on !== ('LT_DETAIL' in (paintMat.defines ?? {}))) {
      paintMat.defines = on ? { ...paintMat.defines, LT_DETAIL: '' } : Object.fromEntries(Object.entries(paintMat.defines ?? {}).filter(([k]) => k !== 'LT_DETAIL'));
      paintMat.needsUpdate = true;
    }
    dirty = true;
  };

  // ---- taps on the car
  const ray = new Raycaster();
  const at = new Vector2();
  let downAt: [number, number] | null = null;
  const api: Livery3d = {
    stage, project, projectDecal, projectFill, coverage, setFinish, setDetail, onTap: null, onBrush: null,
    setBrush(r) {
      brushR = r;
      orbit.enabled = r == null;
      ring.visible = false;
      renderer.domElement.style.cursor = r == null ? '' : 'none';
      dirty = true;
    },
    paintChanged() { tex.needsUpdate = true; dirty = true; },
    async preview(w, h) {
      const old = { pos: camera.position.clone(), aspect: camera.aspect, size: renderer.getSize(new Vector2()), ratio: renderer.getPixelRatio() };
      const target = orbit.target.clone();
      renderer.setPixelRatio(1);
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.position.set(centre.x + size * 0.78, centre.y + size * 0.22, centre.z + size * 0.72);
      camera.lookAt(centre);
      camera.updateProjectionMatrix();
      const ringOn = ring.visible;
      ring.visible = false;
      renderer.render(scene, camera);
      ring.visible = ringOn;
      const blob = await new Promise<Blob>((ok, bad) => renderer.domElement.toBlob((b) => (b ? ok(b) : bad(new Error('no preview'))), 'image/jpeg', 0.9));
      renderer.setPixelRatio(old.ratio);
      renderer.setSize(old.size.x, old.size.y, false);
      camera.position.copy(old.pos);
      camera.aspect = old.aspect;
      camera.updateProjectionMatrix();
      camera.lookAt(target);
      dirty = true;
      return blob;
    },
    look(v) {
      const at: Record<View, [number, number, number]> = {
        home: [0.9, 0.42, 1.05], side: [1.75, 0.12, 0], other: [-1.75, 0.12, 0], top: [0, 1.9, 0.001], front: [0, 0.25, 1.75],
      };
      const [x, y, z] = at[v];
      camera.position.set(centre.x + size * x, centre.y + size * y, centre.z + size * z);
      orbit.target.copy(centre);
      camera.lookAt(centre);
      orbit.update();
      dirty = true;
    },
    fps: () => fps,
    dispose() {
      destroyed = true;
      ro.disconnect();
      orbit.dispose();
      geoms.forEach((g) => g.dispose());
      mats.forEach((m) => m.dispose());
      det.ltDetail.value?.dispose();
      det.ltWeight.value?.dispose();
      paintMat.dispose();
      projMat.dispose();
      ring.geometry.dispose();
      (ring.material as Material).dispose();
      tex.dispose();
      finTex?.dispose();
      rt?.dispose();
      renderer.dispose();
    },
  };
  // ---- the brush: a ring on the car under the pointer; down/move/up go to onBrush
  let brushR: number | null = null, brushing = false;
  const ring = new Mesh(new RingGeometry(0.86, 1, 40), new MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.85, depthTest: false, side: DoubleSide }));
  ring.visible = false;
  ring.renderOrder = 10;
  scene.add(ring);
  const carHit = (e: PointerEvent): CarHit | null => {
    const r = renderer.domElement.getBoundingClientRect();
    at.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(at, camera);
    const hit = ray.intersectObjects(paintMeshes, false)[0];
    if (!hit?.face) return null;
    const na = (hit.object as Mesh).geometry.getAttribute('normal');
    const nv = new Vector3();
    for (const i of [hit.face.a, hit.face.b, hit.face.c]) nv.add(new Vector3(na.getX(i), na.getY(i), na.getZ(i)));
    nv.normalize();
    // the side facing the camera (the meshes are drawn double-sided)
    if (nv.dot(ray.ray.direction) > 0) nv.negate();
    return { p: [hit.point.x, hit.point.y, hit.point.z], n: [nv.x, nv.y, nv.z] };
  };
  const showRing = (h: CarHit | null) => {
    ring.visible = !!h && brushR != null;
    if (h && brushR != null) {
      ring.position.set(h.p[0] + h.n[0] * 0.003, h.p[1] + h.n[1] * 0.003, h.p[2] + h.n[2] * 0.003);
      ring.lookAt(h.p[0] + h.n[0], h.p[1] + h.n[1], h.p[2] + h.n[2]);
      ring.scale.setScalar(brushR);
    }
    dirty = true;
  };
  renderer.domElement.addEventListener('pointerdown', (e) => {
    if (brushR == null) return;
    brushing = true;
    renderer.domElement.setPointerCapture(e.pointerId);
    const h = carHit(e);
    showRing(h);
    api.onBrush?.('down', h);
  });
  renderer.domElement.addEventListener('pointermove', (e) => {
    if (brushR == null) return;
    const h = carHit(e);
    showRing(h);
    if (brushing) api.onBrush?.('move', h);
  });
  const brushUp = () => { if (brushing) { brushing = false; api.onBrush?.('up', null); } };
  renderer.domElement.addEventListener('pointerup', brushUp);
  renderer.domElement.addEventListener('pointercancel', brushUp);
  renderer.domElement.addEventListener('pointerleave', () => { if (brushR != null) { ring.visible = false; dirty = true; } });

  renderer.domElement.addEventListener('pointerdown', (e) => { downAt = [e.clientX, e.clientY]; });
  renderer.domElement.addEventListener('pointerup', (e) => {
    if (brushR != null) return;
    if (!downAt || Math.hypot(e.clientX - downAt[0], e.clientY - downAt[1]) > 6 || !api.onTap) return;
    const r = renderer.domElement.getBoundingClientRect();
    at.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(at, camera);
    const hit = ray.intersectObjects(paintMeshes, false)[0];
    if (!hit?.uv) return;
    // turn the decal upright on the car, from the triangle it landed on
    let o: { rot: number; flip: boolean } | null = null;
    const g = (hit.object as Mesh).geometry;
    if (hit.face) {
      const pa = g.getAttribute('position'), ua = g.getAttribute('uv');
      const ids = [hit.face.a, hit.face.b, hit.face.c];
      const P = ids.map((i) => [pa.getX(i), pa.getY(i), pa.getZ(i)] as [number, number, number]) as [[number, number, number], [number, number, number], [number, number, number]];
      const T = ids.map((i) => ({ x: ua.getX(i), y: ua.getY(i) })) as [{ x: number; y: number }, { x: number; y: number }, { x: number; y: number }];
      o = orient(P, T, paint.width / paint.height);
    }
    api.onTap({ u: hit.uv.x, v: hit.uv.y, rot: o?.rot ?? null, flip: o?.flip ?? false });
  });

  const resize = () => {
    const w = stage.clientWidth, h = stage.clientHeight;
    if (!w || !h) return;
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    // keep the whole car in a tall view (a phone): widen the lens instead of cropping the ends
    camera.fov = camera.aspect >= 1.1 ? 35 : Math.min(70, (2 * Math.atan(Math.tan((17.5 * Math.PI) / 180) * (1.1 / camera.aspect)) * 180) / Math.PI);
    camera.updateProjectionMatrix();
    dirty = true;
  };
  const ro = new ResizeObserver(resize);
  ro.observe(stage);

  let destroyed = false, frames = 0, fpsT = 0, fps = 0;
  const frame = (now: number) => {
    if (destroyed) return;
    if (!stage.isConnected && fpsT) { api.dispose(); return; }
    if (orbit.update()) dirty = true;
    if (dirty) {
      dirty = false;
      renderer.render(scene, camera);
      frames++;
    }
    if (now - fpsT >= 1000) { fps = frames * 1000 / Math.max(1, now - fpsT); frames = 0; fpsT = now; }
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
  return api;
}
