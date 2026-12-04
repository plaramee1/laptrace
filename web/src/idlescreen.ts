// Idle "loading screen" for the phone dash (#/phone) and the full dash (#/dash):
// while no game is sending data, a race-number roundel, the driver's name and
// the time instead of empty gauges. Set up in Settings ▸ Driver (/api/driver).

import './idlescreen.css';
import { pretty } from './api';

export interface Profile {
  enabled: boolean;
  name: string;
  number: number | null;
  team: string;
  /** Two letters, upper case: "CA". */
  country: string;
  /** "#rrggbb". */
  accent: string;
}
export interface DriverInfo {
  profile: Profile;
  /** The game's player name, when laptrace has seen one. */
  seen_name: string | null;
  last: { car: string; track: string; at_ms: number } | null;
}

export const DEFAULT_PROFILE: Profile = { enabled: true, name: '', number: null, team: '', country: '', accent: '#4c9aff' };

/** How long the game must be gone before the idle screen comes back. */
export const GONE_MS = 60_000;
/** Idle time over which the screen dims to its floor (burn-in), and that floor. */
export const DIM_OVER_MS = 10 * 60_000;
export const DIM_FLOOR = 0.4;

/** "CA" → 🇨🇦. Anything else → "". */
export function flagEmoji(cc: string): string {
  const c = cc.trim().toUpperCase();
  if (!/^[A-Z]{2}$/.test(c)) return '';
  return String.fromCodePoint(...[...c].map((ch) => 0x1f1e6 + ch.charCodeAt(0) - 65));
}

/** The name on screen: the one typed in Settings, else the game's. */
export function shownName(p: Profile, seen: string | null): string {
  return p.name.trim() || (seen ?? '').trim();
}

/** Two letters for the roundel when there is no number. */
export function initials(name: string): string {
  const w = name.trim().split(/\s+/).filter(Boolean);
  if (!w.length) return '';
  return (w.length === 1 ? w[0].slice(0, 2) : w[0][0] + w[w.length - 1][0]).toUpperCase();
}

/** Brightness 1 → DIM_FLOOR over DIM_OVER_MS of being idle. */
export function dimLevel(idleMs: number): number {
  const k = Math.min(1, Math.max(0, idleMs / DIM_OVER_MS));
  return 1 - k * (1 - DIM_FLOOR);
}

/** A small slow wander, in percent of the screen, one step per minute, so no pixel stays lit for hours. */
export function drift(minute: number): { x: number; y: number } {
  const steps = [[0, 0], [2, -1], [-2, 1], [1, 2], [-1, -2], [2, 2], [-2, -2], [0, 1]];
  const [x, y] = steps[((minute % steps.length) + steps.length) % steps.length];
  return { x, y };
}

/** "Last: Mazda MX-5 at Monza · 2 h ago". */
export function lastLine(last: DriverInfo['last'], now: number): string {
  if (!last) return '';
  const min = Math.max(0, Math.round((now - last.at_ms) / 60000));
  const ago = min < 2 ? 'just now' : min < 120 ? `${min} min ago` : min < 48 * 60 ? `${Math.round(min / 60)} h ago` : `${Math.round(min / 1440)} days ago`;
  return `Last: ${pretty(last.car)} at ${pretty(last.track)} · ${ago}`;
}

/** Shows the idle screen at the start, and again once the game has been gone GONE_MS; hides it the moment the game connects. */
export class IdleGate {
  private goneSince: number | null;
  idle = true;
  /** When the current idle stretch began. */
  idleSince: number;
  constructor(now: number) {
    this.goneSince = now;
    this.idleSince = now;
  }
  update(connected: boolean, now: number): boolean {
    if (connected) {
      this.goneSince = null;
      this.idle = false;
    } else {
      if (this.goneSince === null) this.goneSince = now;
      if (!this.idle && now - this.goneSince >= GONE_MS) {
        this.idle = true;
        this.idleSince = now;
      }
    }
    return this.idle;
  }
}

export async function fetchDriver(): Promise<DriverInfo> {
  const r = await fetch('/api/driver');
  if (!r.ok) throw new Error(`driver: HTTP ${r.status}`);
  return (await r.json()) as DriverInfo;
}

export async function saveDriver(p: Profile): Promise<DriverInfo> {
  const r = await fetch('/api/driver', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(p) });
  if (!r.ok) throw new Error((await r.text()).trim() || `HTTP ${r.status}`);
  return (await r.json()) as DriverInfo;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const clock = (d: Date) => d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

/** Put the idle screen over a driving page. `update` with each live message; the returned `destroy` removes it. */
export function mountIdleScreen(): { update(connected: boolean): void; destroy(): void } {
  const gate = new IdleGate(Date.now());
  let info: DriverInfo | null = null;
  let timer: ReturnType<typeof setInterval> | null = null;
  const roundel = el('div', { class: 'idle-roundel' });
  const name = el('div', { class: 'idle-name' });
  const team = el('div', { class: 'idle-team' });
  const time = el('div', { class: 'idle-time' });
  const wait = el('div', { class: 'idle-wait' }, 'Waiting for the game…');
  const next = el('a', { class: 'idle-next', href: '#/launch' });
  const card = el('div', { class: 'idle-card' }, roundel, name, team, el('div', { class: 'idle-foot' }, time, wait, next));
  const root = el('div', { class: 'idle-screen', hidden: '' }, card);

  function draw() {
    const now = Date.now();
    const p = info?.profile ?? DEFAULT_PROFILE;
    root.style.setProperty('--idle-accent', p.accent);
    const num = p.number != null ? String(p.number) : initials(shownName(p, info?.seen_name ?? null));
    roundel.textContent = num;
    roundel.classList.toggle('long', num.length > 2);
    roundel.hidden = num === '';
    const flag = flagEmoji(p.country);
    name.textContent = [shownName(p, info?.seen_name ?? null), flag].filter(Boolean).join(' ');
    team.textContent = p.team;
    team.hidden = !p.team;
    time.textContent = clock(new Date(now));
    const l = lastLine(info?.last ?? null, now);
    next.textContent = l;
    next.hidden = !l;
    const d = drift(Math.floor(now / 60000));
    card.style.transform = `translate(${d.x}vw, ${d.y}vh)`;
    root.style.opacity = String(dimLevel(now - gate.idleSince));
  }

  function sync() {
    const show = gate.idle && (info?.profile.enabled ?? true);
    root.hidden = !show;
    if (show && !timer) { draw(); timer = setInterval(draw, 1000); }
    if (!show && timer) { clearInterval(timer); timer = null; }
  }

  document.body.append(root);
  fetchDriver().then((i) => { info = i; if (timer) draw(); }).catch(() => {});
  sync();
  return {
    update(connected) {
      const was = gate.idle;
      gate.update(connected, Date.now());
      // A fresh stretch: pick up Settings changes made meanwhile.
      if (gate.idle && !was) void fetchDriver().then((i) => { info = i; if (timer) draw(); }).catch(() => {});
      sync();
    },
    destroy() {
      if (timer) clearInterval(timer);
      root.remove();
    },
  };
}

// ---------------------------------------------------------------- Settings ▸ Driver

export function driverSettingsCard(): HTMLElement {
  const sec = el('section', { class: 'combo idle-set' }, el('h3', {}, 'Driver'), el('p', { class: 'muted' }, 'Loading…'));
  fetchDriver().then((i) => {
    const p = i.profile;
    const on = el('input', { type: 'checkbox' }) as HTMLInputElement;
    on.checked = p.enabled;
    const name = el('input', { type: 'text', class: 'nt-in', maxlength: '40', placeholder: i.seen_name ?? 'Your name' }) as HTMLInputElement;
    name.value = p.name;
    const number = el('input', { type: 'number', class: 'nt-in idle-num', min: '0', max: '999', placeholder: '–' }) as HTMLInputElement;
    number.value = p.number != null ? String(p.number) : '';
    const team = el('input', { type: 'text', class: 'nt-in', maxlength: '40', placeholder: 'Team or nickname' }) as HTMLInputElement;
    team.value = p.team;
    const country = el('input', { type: 'text', class: 'nt-in idle-cc', maxlength: '2', placeholder: 'CA', spellcheck: 'false' }) as HTMLInputElement;
    country.value = p.country;
    const flag = el('span', { class: 'idle-flag' });
    const accent = el('input', { type: 'color' }) as HTMLInputElement;
    accent.value = p.accent;
    const save = el('button', { type: 'button', class: 'primary' }, 'Save');
    const status = el('span', { class: 'nt-status' });
    const say = (t: string, cls = '') => { status.textContent = t; status.className = `nt-status ${cls}`; };
    const drawFlag = () => { flag.textContent = flagEmoji(country.value); };
    country.addEventListener('input', drawFlag);
    drawFlag();
    const row = (label: string, ...kids: (Node | string)[]) => el('label', { class: 'nt-row' }, el('span', { class: 'nt-lbl' }, label), ...kids);
    save.onclick = async () => {
      const n = number.value.trim();
      try {
        const out = await saveDriver({
          enabled: on.checked,
          name: name.value,
          number: n === '' ? null : Math.round(Number(n)),
          team: team.value,
          country: country.value,
          accent: accent.value,
        });
        say(out.profile.enabled ? 'Saved. The phone shows this while no game is running.' : 'Saved. The idle screen is off.', 'ok');
      } catch (e) {
        say(String((e as Error).message), 'bad');
      }
    };
    sec.replaceChildren(
      el('h3', {}, 'Driver'),
      el('p', { class: 'muted' }, 'Shown on the phone dash while no game is sending data, and again after the game has been gone a minute. The name defaults to the one the game reports.'),
      el('label', { class: 'nt-row nt-on' }, on, ' Show the idle screen'),
      row('Name', name),
      row('Number', number),
      row('Team', team),
      row('Country', country, flag),
      row('Colour', accent),
      el('div', { class: 'nt-actions' }, save, el('a', { class: 'idle-preview', href: '#/phone' }, 'Open phone dash'), status),
    );
  }).catch((e) => sec.replaceChildren(el('h3', {}, 'Driver'), el('p', { class: 'error' }, `Could not load: ${e}`)));
  return sec;
}
