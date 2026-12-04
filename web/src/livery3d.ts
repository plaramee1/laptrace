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
  MaxEquation, MeshStandardMaterial, PerspectiveCamera, Raycaster, RepeatWrapping, Scene, ShaderMaterial, SRGBColorSpace, Vector2, Vector3,
  WebGLRenderer, WebGLRenderTarget, type Material,
} from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { bounds, orient, paintParts, rgb, type Layer, type MeshPart } from './liverymodel';
import { decalExt, type DecalFrame } from './liverydecal';

export interface Livery3d {
  stage: HTMLElement;
  /** The paint canvas changed: upload it on the next frame. */
  paintChanged(): void;
  /** A projected layer's pixels at w x h, rows from the top (texture v = 0). */
  project(l: Layer, w: number, h: number): Uint8ClampedArray;
  /** A decal painted through the car from its plane (liverydecal.ts), its picture `img`. */
  projectDecal(l: Layer, f: DecalFrame, img: HTMLCanvasElement, w: number, h: number): Uint8ClampedArray;
  /** Which texels the paint's triangles cover (alpha 255), w x h. */
  coverage(w: number, h: number): Uint8ClampedArray;
  /** The finish for the 3D look: a canvas whose G is roughness and B metalness (null: plain). */
  setFinish(c: HTMLCanvasElement | null): void;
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
varying vec3 vPos;
varying vec3 vNrm;
float edge(float d) { float w = max(fwidth(d), 1e-5); return clamp(0.5 - d / w, 0.0, 1.0); }
void main() {
  vec3 n = normalize(vNrm);
  float a = 0.0;
  if (kind == 3) { gl_FragColor = vec4(1.0); return; }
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
    },
  });
  for (const m of paintMeshes) {
    const pm = new Mesh(m.geometry, projMat);
    pm.frustumCulled = false; // the shader places triangles by UV: the camera's frustum means nothing here
    projScene.add(pm);
  }
  const projCam = new PerspectiveCamera(); // unused by the shader, required by render()
  let rt: WebGLRenderTarget | null = null;

  /** Run the projection pass with its uniforms set, read back w x h. */
  const pass = (w: number, h: number): Uint8ClampedArray => {
    if (!rt || rt.width !== w || rt.height !== h) {
      rt?.dispose();
      rt = new WebGLRenderTarget(w, h);
    }
    const prevColor = renderer.getClearColor(new Color()), prevAlpha = renderer.getClearAlpha();
    renderer.setRenderTarget(rt);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    renderer.render(projScene, projCam);
    const buf = new Uint8Array(w * h * 4);
    renderer.readRenderTargetPixels(rt, 0, 0, w, h, buf);
    renderer.setRenderTarget(null);
    renderer.setClearColor(prevColor, prevAlpha);
    // clip y = 2v - 1 puts v = 0 on row 0 of the read-back: already top-down
    return new Uint8ClampedArray(buf.buffer);
  };

  const projectDecal = (l: Layer, f: DecalFrame, img: HTMLCanvasElement, w: number, h: number): Uint8ClampedArray => {
    const u = projMat.uniforms;
    u.kind.value = 2;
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
    const t = new CanvasTexture(img);
    t.flipY = false;
    t.premultiplyAlpha = true; // filter premultiplied: no dark fringe; the shader divides it back out
    t.generateMipmaps = false;
    t.minFilter = LinearFilter;
    u.decal.value = t;
    const out = pass(w, h);
    t.dispose();
    u.decal.value = null;
    return out;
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

  // ---- taps on the car
  const ray = new Raycaster();
  const at = new Vector2();
  let downAt: [number, number] | null = null;
  const api: Livery3d = {
    stage, project, projectDecal, coverage, setFinish, onTap: null,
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
      renderer.render(scene, camera);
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
    fps: () => fps,
    dispose() {
      destroyed = true;
      ro.disconnect();
      orbit.dispose();
      geoms.forEach((g) => g.dispose());
      mats.forEach((m) => m.dispose());
      paintMat.dispose();
      projMat.dispose();
      tex.dispose();
      finTex?.dispose();
      rt?.dispose();
      renderer.dispose();
    },
  };
  renderer.domElement.addEventListener('pointerdown', (e) => { downAt = [e.clientX, e.clientY]; });
  renderer.domElement.addEventListener('pointerup', (e) => {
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
