// The Lights page (#/lights, Car › Lights; #347): WLED controllers, the LED
// layout (any strips and matrices, on any controller), what each segment
// shows (a priority list of roles) and how, a live preview of the frames
// the server renders, and test modes that play to the real LEDs (orientation pattern, simulated lap). A
// save applies at once. Settings keeps only the on/off switch and a link here.

import './lights.css';
import { pageHead } from './pagehead';
import {
  addDevice, addRole, addSegment, addStop, AMBIENT_MODES, chain, conditional, decodeLeds, deviceLeds, FLAG_COLOURS, FLAGS, hexRgb, layoutProblem,
  moveRole, moveSegment, previewColour, removeDevice, removeRole, removeSegment, rgbHex, ROLE_WHEN, roleName, ROLES, rolesText, segCount, segLabel,
  segmentGrid, statusText, toggleFlag, toSave, totalLeds, updateDevice, updateSegment, withDefaults, MAX_HOLD_MS, MAX_LEDS, MAX_ROLES, MAX_SIDE,
  type Flag, type LightsConfig, type LightsFrame, type Rgb, type Role, type Segment,
} from './lights';

type Kids = (Node | string)[];

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: Kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function num(value: number, min: number, max: number, on: (v: number) => void, step = 1): HTMLInputElement {
  const i = el('input', { type: 'number', class: 'wl-num', value: String(value), min: String(min), max: String(max), step: String(step) }) as HTMLInputElement;
  i.onchange = () => on(+i.value);
  return i;
}

function check(on: boolean, set: (v: boolean) => void): HTMLInputElement {
  const i = el('input', { type: 'checkbox' }) as HTMLInputElement;
  i.checked = on;
  i.onchange = () => set(i.checked);
  return i;
}

function select<T extends string>(value: T, options: [T, string][], set: (v: T) => void): HTMLSelectElement {
  const s = el('select', { class: 'wl-sel' }, ...options.map(([v, t]) => el('option', { value: v }, t))) as HTMLSelectElement;
  s.value = value;
  s.onchange = () => set(s.value as T);
  return s;
}

function colour(c: Rgb, set: (c: Rgb) => void): HTMLInputElement {
  const i = el('input', { type: 'color', class: 'wl-col', value: rgbHex(c) }) as HTMLInputElement;
  i.onchange = () => set(hexRgb(i.value));
  return i;
}

function range(value: number, set: (v: number) => void, label: (v: number) => string): HTMLElement {
  const i = el('input', { type: 'range', min: '0', max: '255', value: String(value) }) as HTMLInputElement;
  const v = el('span', { class: 'wl-val' }, label(value));
  i.oninput = () => { v.textContent = label(+i.value); };
  i.onchange = () => set(+i.value);
  return el('span', { class: 'wl-range-in' }, i, v);
}

const pct = (v: number) => `${Math.round((v / 255) * 100)}%`;
const opt = (label: string, ...kids: Kids) => el('label', { class: 'wl-opt' }, el('span', { class: 'wl-opt-l' }, label), ...kids);

async function errText(r: Response) { return (await r.text()).trim() || `HTTP ${r.status}`; }

/** The page. Returns its clean-up (stops the preview polling). */
export function showLights(app: HTMLElement): () => void {
  let stopped = false;
  app.replaceChildren(pageHead({ title: 'Lights' }), el('p', { class: 'muted' }, 'Loading…'));
  void (async () => {
    let j: { config: LightsConfig; defaults: LightsConfig; example: Segment[]; multi?: Segment[] };
    try {
      const r = await fetch('/api/lights');
      if (!r.ok) throw new Error(await errText(r));
      j = await r.json();
    } catch (e) {
      app.replaceChildren(pageHead({ title: 'Lights' }), el('p', { class: 'error' }, `Could not load: ${e}`));
      return;
    }
    let saved = withDefaults(j.config);
    let c = withDefaults(j.config);
    const example = j.example;
    const multi = j.multi ?? [];
    const smallDefault = withDefaults(j.defaults).segments;
    let open = new Set<number>(c.segments.map((_, i) => i).slice(0, 1));
    let lastStatus: LightsFrame['status'] | null = null;

    const status = el('span', { class: 'wl-status' });
    let hold = 0;
    const say = (text: string, kind = '', ms = 3000) => { status.textContent = text; status.className = `wl-status ${kind}`; hold = Date.now() + ms; };
    const dirty = el('span', { class: 'wl-dirty' });
    const problem = el('div', { class: 'wl-problem' });
    const devicesBox = el('div', { class: 'wl-devices' });
    const layoutBox = el('div', { class: 'wl-layout' });
    const preview = el('div', { class: 'wl-preview' }, el('p', { class: 'muted' }, 'Waiting for a frame…'));

    const set = (next: LightsConfig, redraw = true) => {
      c = next;
      const changed = toSave(c) !== toSave(saved);
      dirty.textContent = changed ? 'Unsaved changes' : '';
      problem.textContent = layoutProblem(c) ?? '';
      if (redraw) draw();
    };

    // ---- top bar
    const master = check(c.enabled, (v) => set({ ...c, enabled: v }, false));
    const save = el('button', { type: 'button', class: 'primary' }, 'Save');
    save.onclick = async () => {
      const p = layoutProblem(c);
      if (p) return say(p, 'bad', 5000);
      const r = await fetch('/api/lights/config', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: toSave(c) });
      if (!r.ok) return say(await errText(r), 'bad', 5000);
      saved = withDefaults(await r.json());
      set(withDefaults(saved));
      say(saved.enabled ? 'Saved — the lights use it now.' : 'Saved. The switch is off: nothing is sent.', 'ok');
    };
    const test = (kind: 'pattern' | 'lap' | 'stop', label: string) => {
      const b = el('button', { type: 'button' }, label);
      b.onclick = async () => {
        const r = await fetch(`/api/lights/test?kind=${kind}`, { method: 'POST' });
        if (kind === 'stop') return say('Test stopped.');
        const what = kind === 'lap'
          ? 'Simulated lap for 40 s: rpm through the gears to the limiter, a yellow then a blue flag, into the pit lane with the limiter and out, a chequered flag on a personal best.'
          : 'Test pattern for 6 s: on each matrix red = top left, green = top row, blue = left column; the 2nd matrix adds a red dot down the diagonal, the 3rd two…';
        say(r.ok ? what : `${what} ${await errText(r)}`, r.ok ? 'ok' : 'bad', kind === 'lap' ? 8000 : 6000);
      };
      return b;
    };

    // ---- devices
    const drawDevices = () => {
      devicesBox.replaceChildren(...c.devices.map((d, i) => {
        const name = el('input', { type: 'text', class: 'wl-name', value: d.name }) as HTMLInputElement;
        name.onchange = () => set(updateDevice(c, i, { name: name.value }));
        const host = el('input', { type: 'text', class: 'wl-in', value: d.host, spellcheck: 'false', placeholder: 'wled.local or 192.168.1.50' }) as HTMLInputElement;
        host.onchange = () => set(updateDevice(c, i, { host: host.value.trim() }), false);
        const result = el('span', { class: 'wl-check' });
        const chk = el('button', { type: 'button' }, 'Check address');
        chk.onclick = async () => {
          result.textContent = '…';
          const r = await fetch('/api/lights/check', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(c.devices[i]) });
          result.textContent = r.ok ? `Found: ${(await r.json()).address}` : await errText(r);
          result.className = `wl-check ${r.ok ? 'ok' : 'bad'}`;
        };
        const used = c.segments.some((s) => s.device === i);
        const del = el('button', { type: 'button', class: 'wl-del', title: used ? 'Move or remove its segments first' : 'Remove' }, '×');
        if (used || c.devices.length === 1) del.setAttribute('disabled', '');
        del.onclick = () => set(removeDevice(c, i));
        const st = lastStatus?.devices[i];
        return el('div', { class: 'wl-device' },
          name, host,
          select(d.protocol, [['ddp', 'DDP (UDP 4048)'], ['drgb', 'DRGB/DNRGB (UDP 21324)']], (v) => set(updateDevice(c, i, { protocol: v }))),
          el('label', {}, 'port ', num(d.port, 0, 65535, (v) => set(updateDevice(c, i, { port: v }))), el('span', { class: 'muted' }, ' 0 = default')),
          chk, result,
          el('span', { class: 'wl-range' }, `${deviceLeds(c, i)} LEDs${st?.sending ? ' · sending' : ''}`),
          del);
      }));
    };

    // ---- layout
    const behaviour = (s: Segment, i: number): HTMLElement => {
      const up = (p: Partial<Segment>, redraw = true) => set(updateSegment(c, i, p), redraw);
      const has = (r: Role) => s.roles.includes(r);
      const box = el('div', { class: 'wl-beh' });
      box.append(opt('Brightness', range(s.brightness, (v) => up({ brightness: v }, false), pct)));
      if (s.roles.length > 1 && s.roles.some(conditional)) {
        box.append(opt('Hold', el('label', {}, 'keep a pit or flag picture at least ', num(s.hold_ms, 0, MAX_HOLD_MS, (v) => up({ hold_ms: v }, false), 100), ' ms'),
          el('span', { class: 'muted' }, 'so a signal that flickers does not flicker the LEDs (0 = switch at once)')));
      }
      if (has('shift') || has('gear')) {
        const own = s.shift_start != null;
        box.append(opt('Rpm range',
          el('label', {}, check(own, (v) => up(v ? { shift_start: c.shift_start, shift_full: c.shift_full } : { shift_start: null, shift_full: null })), ' its own'),
          ...(own ? [
            el('label', {}, 'starts at ', num(Math.round((s.shift_start ?? 0.8) * 100), 30, 98, (v) => up({ shift_start: v / 100 }, false)), '%'),
            el('label', {}, 'flashes at ', num(Math.round((s.shift_full ?? 0.97) * 100), 31, 100, (v) => up({ shift_full: v / 100 }, false)), '% of the limiter'),
          ] : [el('span', { class: 'muted' }, `the page’s: ${Math.round(c.shift_start * 100)}–${Math.round(c.shift_full * 100)}%`)])));
        box.append(opt('Limiter flash', colour(s.limit_colour, (v) => up({ limit_colour: v }, false))));
      }
      if (has('shift')) {
        box.append(opt('Fills', select(s.fill, [['start', 'from the start'], ['centre', 'from the centre out'], ['edges', 'from both ends in']], (v) => up({ fill: v }, false))));
        const stops = s.stops.map((st, k) => el('span', { class: 'wl-stop' },
          'from ', num(Math.round(st.at * 100), 0, 100, (v) => up({ stops: s.stops.map((x, m) => (m === k ? { ...x, at: v / 100 } : x)).sort((a, b) => a.at - b.at) })), '% ',
          colour(st.colour, (v) => up({ stops: s.stops.map((x, m) => (m === k ? { ...x, colour: v } : x)) }, false)),
          ...(s.stops.length > 1 ? [(() => { const b = el('button', { type: 'button', class: 'wl-x', title: 'Remove colour' }, '×'); b.onclick = () => up({ stops: s.stops.filter((_, m) => m !== k) }); return b; })()] : [])));
        const add = el('button', { type: 'button', class: 'wl-x' }, '+');
        add.onclick = () => up(addStop(s));
        box.append(opt('Colours', ...stops, ...(s.stops.length < 8 ? [add] : [])));
      }
      if (has('flags') || has('shift') || has('chequered')) {
        const list = FLAGS.map(([f, label]) => {
          const shown = !s.flags_hidden.includes(f);
          const col = s.flag_colours[f] ?? FLAG_COLOURS[f];
          return el('span', { class: 'wl-flag' },
            el('label', {}, check(shown, (v) => up(toggleFlag(s, f, v), false)), ` ${label}`),
            colour(col, (v) => up({ flag_colours: { ...s.flag_colours, [f]: v } as Partial<Record<Flag, Rgb>> }, false)));
        });
        box.append(opt(has('flags') ? 'Flags' : has('shift') ? 'Flags (when no flag segment)' : 'Flag colours', el('span', { class: 'wl-flags' }, ...list)));
        if (has('flags')) box.append(opt('Blink', el('label', {}, check(s.flag_blink, (v) => up({ flag_blink: v }, false)), ' flash the flag on and off')));
      }
      if (has('pit') || has('shift')) {
        box.append(opt(has('pit') ? 'Pit limiter' : 'Pit limiter (when no pit segment)', colour(s.pit_colour, (v) => up({ pit_colour: v }, false)),
          el('label', {}, 'blinks every ', num(s.pit_blink_ms, 0, 5000, (v) => up({ pit_blink_ms: v }, false), 50), ' ms (0 = steady)')));
      }
      if (has('gear')) {
        box.append(opt('Gear', colour(s.gear_colour, (v) => up({ gear_colour: v }, false)),
          ...(s.kind === 'matrix'
            ? [select(s.gear_font, [['large', '5×7 digit'], ['small', '3×5 digit']], (v) => up({ gear_font: v }, false))]
            : [el('span', { class: 'muted' }, 'on a strip: one LED per gear, red first LED for reverse')])));
      }
      if (has('ambient')) {
        box.append(opt('Colour', select(s.ambient_mode, AMBIENT_MODES, (v) => up({ ambient_mode: v })),
          ...(s.ambient_mode === 'fixed' || s.ambient_mode === 'auto' ? [colour(s.ambient_colour, (v) => up({ ambient_colour: v }, false))] : [])));
        box.append(opt('Level', range(Math.round(s.ambient_level * 255), (v) => up({ ambient_level: v / 255 }, false), pct)));
        box.append(el('p', { class: 'muted wl-note' }, 'Flashes purple on a personal best.'));
      }
      return box;
    };

    /** The priority list: one chip per role, reorder / remove, and an add menu. */
    const roleChips = (s: Segment, i: number): HTMLElement => {
      const up = (p: Partial<Segment>) => { open.add(i); set(updateSegment(c, i, p)); };
      const small = (t: string, title: string, on: () => void, off = false) => {
        const b = el('button', { type: 'button', class: 'wl-chip-b', title }, t);
        if (off) b.setAttribute('disabled', '');
        b.onclick = on;
        return b;
      };
      const chips = s.roles.map((r, k) => el('span', { class: `wl-chip role-${r}`, title: `${roleName(r)}: ${ROLE_WHEN[r]}`, 'data-role': r },
        small('‹', 'Higher priority', () => up(moveRole(s, k, -1)), k === 0),
        el('span', { class: 'wl-chip-l' }, roleName(r)),
        small('›', 'Lower priority', () => up(moveRole(s, k, 1)), k === s.roles.length - 1),
        small('×', 'Remove', () => up(removeRole(s, k)), s.roles.length <= 1)));
      const left = ROLES.filter(([r]) => !s.roles.includes(r));
      const add = el('select', { class: 'wl-sel wl-add-role' }, el('option', { value: '' }, '+ add'), ...left.map(([v, t]) => el('option', { value: v }, t))) as HTMLSelectElement;
      add.onchange = () => { if (add.value) up(addRole(s, add.value as Role)); };
      if (!left.length || s.roles.length >= MAX_ROLES) add.setAttribute('disabled', '');
      return el('div', { class: 'wl-roles' },
        el('span', { class: 'wl-roles-l' }, 'Shows, in order of priority'),
        el('span', { class: 'wl-chips' }, ...chips.flatMap((ch, k) => (k ? [el('span', { class: 'wl-arrow' }, '→'), ch] : [ch]))), add,
        el('span', { class: 'muted wl-roles-hint' }, s.roles.length > 1
          ? 'The first that has something to show now wins (pit: limiter on or in the pit lane; flags: a flag is out); the last is the fallback.'
          : 'Add a pit, flag or chequered role in front to let this segment show it when it happens.'));
    };

    const segmentCard = (s: Segment, i: number): HTMLElement => {
      const up = (p: Partial<Segment>, redraw = true) => set(updateSegment(c, i, p), redraw);
      const name = el('input', { type: 'text', class: 'wl-name', value: s.name, placeholder: `Segment ${i + 1}` }) as HTMLInputElement;
      name.onchange = () => up({ name: name.value }, false);
      const size = s.kind === 'strip'
        ? [el('label', {}, 'LEDs ', num(s.length, 1, MAX_LEDS, (v) => up({ length: v }))), el('label', {}, check(s.reverse, (v) => up({ reverse: v }, false)), ' from the far end')]
        : [
          el('label', {}, num(s.width, 1, MAX_SIDE, (v) => up({ width: v })), '×', num(s.height, 1, MAX_SIDE, (v) => up({ height: v }))),
          el('label', {}, check(s.serpentine, (v) => up({ serpentine: v }, false)), ' zig-zag'),
          el('label', {}, 'turned ', select(String(s.rotate), [['0', '0°'], ['90', '90°'], ['180', '180°'], ['270', '270°']], (v) => up({ rotate: +v }, false))),
          el('label', {}, check(s.flip, (v) => up({ flip: v }, false)), ' mirrored'),
        ];
      const btn = (t: string, title: string, on: () => void) => { const b = el('button', { type: 'button', class: 'wl-x', title }, t); b.onclick = on; return b; };
      const isOpen = open.has(i);
      const toggle = btn(isOpen ? '▾' : '▸', isOpen ? 'Hide options' : 'Options', () => { if (isOpen) open.delete(i); else open.add(i); draw(); });
      const head = el('div', { class: 'wl-seg-head' },
        toggle, name,
        ...(c.devices.length > 1 ? [select(String(s.device), c.devices.map((d, k) => [String(k), d.name || `WLED ${k + 1}`] as [string, string]), (v) => up({ device: +v }))] : []),
        select(s.kind, [['strip', 'Strip'], ['matrix', 'Matrix']], (v) => up({ kind: v })),
        el('label', {}, 'first LED ', num(s.start, 0, MAX_LEDS - 1, (v) => up({ start: v }))),
        ...size,
        el('span', { class: 'wl-range' }, `LEDs ${s.start}..${s.start + segCount(s) - 1}`),
        el('span', { class: 'wl-btns' },
          btn('↑', 'Move up', () => { open = new Set([...open].map((k) => (k === i ? i - 1 : k === i - 1 ? i : k))); set(moveSegment(c, i, -1)); }),
          btn('↓', 'Move down', () => { open = new Set([...open].map((k) => (k === i ? i + 1 : k === i + 1 ? i : k))); set(moveSegment(c, i, 1)); }),
          btn('×', 'Remove', () => { open = new Set([...open].filter((k) => k !== i).map((k) => (k > i ? k - 1 : k))); set(removeSegment(c, i)); })));
      return el('div', { class: `wl-seg role-${s.roles[0]}` }, head, roleChips(s, i), ...(isOpen ? [behaviour(s, i)] : []));
    };

    const chainBar = (d: number): HTMLElement => {
      const parts = chain(c, d);
      const n = Math.max(1, deviceLeds(c, d));
      return el('div', { class: 'wl-chain' }, ...parts.map((p) => {
        const s = p.seg == null ? null : c.segments[p.seg];
        const label = s ? `${segLabel(s, p.seg!)} · ${rolesText(s.roles)} · ${p.start}..${p.end - 1}` : `unused ${p.start}..${p.end - 1}`;
        return el('span', { class: `wl-link ${s ? `role-${s.roles[0]}` : 'gap'}`, style: `flex-grow:${p.end - p.start}`, title: label }, (p.end - p.start) / n > 0.08 ? label : '');
      }));
    };

    const drawLayout = () => {
      const strip = el('button', { type: 'button' }, '+ Strip');
      strip.onclick = () => { open.add(c.segments.length); set(addSegment(c, 'strip')); };
      const matrix = el('button', { type: 'button' }, '+ Matrix');
      matrix.onclick = () => { open.add(c.segments.length); set(addSegment(c, 'matrix')); };
      const preset = (t: string, segs: Segment[]) => {
        const b = el('button', { type: 'button', class: 'wl-preset' }, t);
        b.onclick = () => { open = new Set(); set({ ...c, segments: withDefaults({ segments: segs }).segments.map((s) => ({ ...s, device: 0 })) }); say('Layout replaced. Save to keep it.'); };
        return b;
      };
      layoutBox.replaceChildren(
        ...c.devices.map((d, k) => el('div', { class: 'wl-chain-row' }, el('span', { class: 'wl-chain-name' }, `${d.name || `WLED ${k + 1}`} (${deviceLeds(c, k)} LEDs)`), chainBar(k))),
        el('div', { class: 'wl-segs' }, ...c.segments.map(segmentCard)),
        el('div', { class: 'wl-row' }, strip, matrix, el('span', { class: 'muted' }, 'or start from'), preset('16-LED shift bar', smallDefault),
          ...(multi.length ? [preset('Multi-purpose 8×8: pit → flag → gear', multi)] : []), preset('Example: 300-LED strip + two 8×8', example),
          el('span', { class: 'wl-total' }, `${totalLeds(c)} LEDs in total`)),
      );
    };

    const draw = () => { drawDevices(); drawLayout(); };

    const addDev = el('button', { type: 'button' }, '+ Controller');
    addDev.onclick = () => set(addDevice(c));
    const gl = el('div', { class: 'wl-row' },
      el('label', {}, 'Rate ', num(c.fps, 30, 60, (v) => set({ ...c, fps: v }, false)), ' fps'),
      el('label', {}, 'Brightness cap ', range(c.brightness, (v) => set({ ...c, brightness: v }, false), pct)),
      el('label', {}, 'Shift lights from ', num(Math.round(c.shift_start * 100), 30, 98, (v) => set({ ...c, shift_start: v / 100 }, false)), '%'),
      el('label', {}, 'flash at ', num(Math.round(c.shift_full * 100), 31, 100, (v) => set({ ...c, shift_full: v / 100 }, false)), '% of the limiter'));

    app.replaceChildren(
      pageHead({ title: 'Lights', sub: 'LED strips and matrices on WLED controllers: shift lights, flags, pit limiter, gear and ambient light from the live telemetry.' }),
      el('section', { class: 'combo wled wl-top' },
        el('div', { class: 'wl-row' }, el('label', { class: 'wl-on' }, master, ' Send to the lights'), save, dirty, test('pattern', 'Test pattern'), test('lap', 'Simulated lap'), test('stop', 'Stop test')),
        el('div', { class: 'wl-row' }, status), problem, preview),
      el('section', { class: 'combo wled' }, el('h3', {}, 'Controllers'),
        el('p', { class: 'muted' }, 'Each WLED controller by address. Give WLED the plain LED count per output (no 2D matrix set-up: laptrace does the mapping). DDP is always on in WLED; DRGB needs “UDP realtime” in its sync settings.'),
        devicesBox, el('div', { class: 'wl-row' }, addDev), gl),
      el('section', { class: 'combo wled' }, el('h3', {}, 'Layout'),
        el('p', { class: 'muted' }, 'How the LEDs are chained on each controller, and what each part shows. One segment can show several things in order of priority — e.g. pit → flags → gear: the pit limiter in the pit lane, the flag when there is one, the gear otherwise. A shift-lights segment also shows flags and the pit limiter when no segment lists them.'),
        layoutBox),
    );
    set(c);

    // ---- preview: poll the server's latest frames while the page is open.
    const drawPreview = (f: LightsFrame) => {
      const key = JSON.stringify(f.segments);
      if (preview.dataset.key !== key) {
        preview.dataset.key = key;
        const strips = el('div', { class: 'wl-strips' });
        const grids = el('div', { class: 'wl-grids' });
        f.segments.forEach((s, i) => {
          const name = `${segLabel(s, i)} · ${rolesText(s.roles)}`;
          const now = el('div', { class: 'wl-now', 'data-now': String(i) });
          if (s.kind === 'strip') {
            strips.append(el('div', { class: 'wl-caption' }, `${name} (${s.length} LEDs) `, now), el('canvas', { class: 'wl-strip', 'data-i': String(i), width: '900', height: '18' }));
          } else {
            const px = Math.max(4, Math.min(16, Math.floor(160 / Math.max(s.width, s.height))));
            grids.append(el('figure', {}, el('canvas', { class: 'wl-m', 'data-i': String(i), width: String(s.width * px), height: String(s.height * px) }), el('figcaption', {}, `${name} (${s.width}×${s.height})`), now));
          }
        });
        preview.replaceChildren(...(f.segments.length ? [strips, grids] : [el('p', { class: 'muted' }, 'No segments yet.')]));
      }
      for (const n of preview.querySelectorAll<HTMLElement>('[data-now]')) {
        const i = +n.dataset.now!;
        const r = f.showing?.[i];
        const multiRole = (f.segments[i]?.roles.length ?? 0) > 1;
        n.textContent = r && multiRole ? `showing: ${roleName(r)}` : '';
        n.className = `wl-now${r && multiRole ? ` role-${r}` : ''}`;
      }
      const leds = f.devices.map(decodeLeds);
      for (const cv of preview.querySelectorAll<HTMLCanvasElement>('canvas[data-i]')) {
        const s = f.segments[+cv.dataset.i!];
        const ctx = cv.getContext('2d');
        if (!s || !ctx) continue;
        const g = segmentGrid(leds[s.device] ?? [], s);
        ctx.fillStyle = '#050505';
        ctx.fillRect(0, 0, cv.width, cv.height);
        const cw = cv.width / g[0].length, ch = cv.height / g.length;
        g.forEach((row, y) => row.forEach((col, x) => {
          ctx.fillStyle = previewColour(col, f.brightness);
          if (s.kind === 'strip') { ctx.fillRect(x * cw, 0, Math.max(1, cw - 0.4), ch); return; }
          ctx.beginPath();
          ctx.arc(x * cw + cw / 2, y * ch + ch / 2, Math.min(cw, ch) * 0.4, 0, Math.PI * 2);
          ctx.fill();
        }));
      }
    };
    const tick = async () => {
      if (stopped || !app.contains(preview)) return;
      try {
        const r = await fetch('/api/lights/frame');
        if (r.ok) {
          const f = (await r.json()) as LightsFrame;
          lastStatus = f.status;
          drawPreview(f);
          if (Date.now() > hold) { const s = statusText(f.status, c); status.textContent = s.text; status.className = `wl-status ${s.kind}`; }
        }
      } catch { /* server restarting */ }
      setTimeout(tick, 66);
    };
    void tick();
  })();
  return () => { stopped = true; };
}

/** Settings → Lights: the on/off switch and a link to the Lights page. */
export function lightsSettingsCard(): HTMLElement {
  const sec = el('section', { class: 'combo wled' }, el('h3', {}, 'Lights'));
  const status = el('span', { class: 'wl-status' });
  const on = el('input', { type: 'checkbox' }) as HTMLInputElement;
  on.disabled = true;
  sec.append(
    el('p', { class: 'muted' }, 'WLED strips and matrices: shift lights, flags, pit limiter, gear, ambient light. Controllers, layout, options and test modes are on the Lights page.'),
    el('div', { class: 'wl-row' }, el('label', { class: 'wl-on' }, on, ' Send to the lights'), el('a', { href: '#/lights' }, 'Open the Lights page →'), status),
  );
  void (async () => {
    try {
      const r = await fetch('/api/lights');
      if (!r.ok) throw new Error(await errText(r));
      const c = withDefaults((await r.json()).config);
      on.checked = c.enabled;
      on.disabled = false;
      on.onchange = async () => {
        const r2 = await fetch('/api/lights/config', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: toSave({ ...c, enabled: on.checked }) });
        if (r2.ok) { c.enabled = on.checked; status.textContent = on.checked ? 'On.' : 'Off: nothing is sent.'; status.className = 'wl-status ok'; }
        else { on.checked = c.enabled; status.textContent = await errText(r2); status.className = 'wl-status bad'; }
      };
    } catch (e) {
      status.textContent = `Could not load: ${e}`;
      status.className = 'wl-status bad';
    }
  })();
  return sec;
}
