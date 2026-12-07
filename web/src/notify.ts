// Session summary on the iPhone (#72): the settings page. A summary goes to
// an ntfy topic when a session ends (stopped in the pits for 2 min, game
// closed, or 10 min without a lap); the ntfy iOS app subscribes to it.

import './notify.css';
import { pageHead } from './pagehead';
import { spokenDebriefSettings } from './spokendebrief';
import { banterPreview } from './banter';
import { cspGhostCard } from './cspghost';
import { videoSettingsCard } from './obssetup';
import { clipsSettingsCard } from './clips'; // #305
import { backgroundSettingsCard } from './background';
import { driverSettingsCard } from './idlescreen';
import { pitwallIdleSettings } from './pitwallidle';
import { lightsSettingsCard } from './lightspage'; // #347
import { shakerSettingsCard } from './shaker'; // Settings → Shakers: on/off + link

export interface NotifySettings {
  enabled: boolean;
  server: string;
  topic: string;
  /** Site address the push opens; empty = this machine's name. */
  link: string;
}
export interface NotifySettingsOut extends NotifySettings { default_link: string }
export interface Summary { title: string; body: string; click: string; tags: string }

/** A private topic nobody will guess: "laptrace-" and 16 random letters/digits. */
export function randomTopic(rand: () => number = Math.random): string {
  const a = 'abcdefghijkmnpqrstuvwxyz23456789';
  let s = 'laptrace-';
  for (let i = 0; i < 16; i++) s += a[Math.floor(rand() * a.length) % a.length];
  return s;
}

/** Same rules as the server (notify.rs `Settings::problem`). */
export function settingsProblem(s: Pick<NotifySettings, 'server' | 'topic'>): string | null {
  const server = s.server.trim();
  if (!/^https?:\/\/./.test(server) || server.length < 10) return 'Server must be an http:// or https:// address';
  const t = s.topic.trim();
  if (!t) return 'Pick a topic';
  if (t.length > 64 || !/^[A-Za-z0-9_-]+$/.test(t)) return 'Topic: letters, digits, - and _ only (max 64)';
  return null;
}

/** The address to subscribe to in the ntfy app. */
export function topicUrl(s: Pick<NotifySettings, 'server' | 'topic'>): string {
  return `${s.server.trim().replace(/\/+$/, '')}/${s.topic.trim()}`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function errorText(r: Response): Promise<string> {
  const t = (await r.text()).trim();
  return t || `HTTP ${r.status}`;
}

export async function showSettings(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading settings…'));
  let s: NotifySettingsOut;
  try {
    const r = await fetch('/api/notify/settings');
    if (!r.ok) throw new Error(await errorText(r));
    s = await r.json();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load settings: ${e}`));
    return;
  }

  const enabled = el('input', { type: 'checkbox', id: 'nt-on' }) as HTMLInputElement;
  enabled.checked = s.enabled;
  const server = el('input', { type: 'url', class: 'nt-in', value: s.server, spellcheck: 'false' }) as HTMLInputElement;
  const topic = el('input', { type: 'text', class: 'nt-in', value: s.topic, spellcheck: 'false', placeholder: 'a private name nobody will guess' }) as HTMLInputElement;
  const link = el('input', { type: 'url', class: 'nt-in', value: s.link, spellcheck: 'false', placeholder: s.default_link }) as HTMLInputElement;
  const gen = el('button', { type: 'button' }, 'Random');
  const save = el('button', { type: 'button', class: 'primary' }, 'Save');
  const test = el('button', { type: 'button' }, 'Send test');
  const status = el('span', { class: 'nt-status' });
  const sub = el('p', { class: 'muted nt-sub' });
  const current = (): NotifySettings => ({ enabled: enabled.checked, server: server.value.trim(), topic: topic.value.trim(), link: link.value.trim() });
  const say = (text: string, cls = '') => { status.textContent = text; status.className = `nt-status ${cls}`; };
  const drawSub = () => {
    const c = current();
    sub.replaceChildren();
    if (!settingsProblem(c)) sub.append('In the ntfy app: + → subscribe to ', el('code', {}, c.topic), c.server.replace(/\/+$/, '') === 'https://ntfy.sh' ? '' : ` on ${c.server}`, '.');
  };
  for (const i of [server, topic]) i.addEventListener('input', () => { drawSub(); say(''); });
  gen.onclick = () => { topic.value = randomTopic(); drawSub(); say('Save to keep it.'); };
  save.onclick = async () => {
    const c = current();
    const p = c.enabled ? settingsProblem(c) : null;
    if (p) return say(p, 'bad');
    const r = await fetch('/api/notify/settings', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(c) });
    say(r.ok ? (c.enabled ? 'Saved. Summaries are on.' : 'Saved. Summaries are off.') : await errorText(r), r.ok ? 'ok' : 'bad');
  };
  test.onclick = async () => {
    const c = current();
    const p = settingsProblem(c);
    if (p) return say(p, 'bad');
    say('Sending…');
    test.setAttribute('disabled', '');
    try {
      const r = await fetch('/api/notify/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(c) });
      say(r.ok ? `Sent to ${topicUrl(c)}` : await errorText(r), r.ok ? 'ok' : 'bad');
    } finally {
      test.removeAttribute('disabled');
    }
  };
  drawSub();

  const preview = el('div', { class: 'nt-preview' }, el('p', { class: 'muted' }, 'No session yet.'));
  fetch('/api/notify/preview').then(async (r) => {
    if (!r.ok) return;
    const m = (await r.json()) as Summary;
    preview.replaceChildren(
      el('div', { class: 'nt-card' }, el('div', { class: 'nt-title' }, m.title), el('pre', { class: 'nt-body' }, m.body), el('a', { class: 'nt-click', href: m.click }, m.click)),
      el('p', { class: 'muted' }, 'The latest session, as it would be sent. Corners the coach sorted are added live.'),
    );
  }).catch(() => {});

  const row = (label: string, ...kids: (Node | string)[]) => el('label', { class: 'nt-row' }, el('span', { class: 'nt-lbl' }, label), ...kids);
  app.replaceChildren(
    pageHead({ title: 'Settings' }),
    driverSettingsCard(), // Settings → Driver: phone idle screen
    pitwallIdleSettings(), // Settings → Pit wall idle screen
    lightsSettingsCard(), // Settings → Lights: WLED (#347)
    shakerSettingsCard(), // Settings → Shakers: on/off, the rest on #/shaker
    spokenDebriefSettings(),
    banterPreview(),
    cspGhostCard(),
    videoSettingsCard(), // Settings → Video, Set up OBS for me (#267)
    clipsSettingsCard(), // Settings → Video: clips folder (#305)
    backgroundSettingsCard(), // Settings → Appearance, page background (#271)
    el('section', { class: 'combo nt' },
      el('h3', {}, 'Session summary on the iPhone'),
      el('p', { class: 'muted' }, 'When a session ends — stopped in the pits for 2 min, game closed, or 10 min without a lap — one push with laps, best and PB, corners sorted and pressure advice. Sent through ntfy; nothing is sent while this is off.'),
      el('label', { class: 'nt-row nt-on' }, enabled, ' Send a summary when a session ends'),
      row('Server', server),
      row('Topic', topic, gen),
      row('Link to', link),
      sub,
      el('div', { class: 'nt-actions' }, save, test, status),
    ),
    el('section', { class: 'combo nt' }, el('h3', {}, 'Message'), preview),
  );
}
