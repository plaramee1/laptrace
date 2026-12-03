// RL driver setup checklist (#219) and the page's tabs (#221).
//
// GET /api/mldrive/setup (crates/server/src/mlsetup.rs) detects each step live:
// pad on before the game, the game has it open, bound (a short steering sweep
// the game must follow), calibrated for this car, automatic gearbox, car in
// the pits or on the line. Each open item shows its fix and, where the page
// can do it, a button.

import './mlsetup.css';

export type ItemState = 'ok' | 'bad' | 'unknown' | 'checking' | 'ask';

export interface SetupItem {
  key: string;
  label: string;
  state: ItemState;
  detail: string;
  fix: string | null;
}

export interface SetupView {
  game: string | null;
  car: string | null;
  items: SetupItem[];
  can_check: boolean;
  check_s: number;
}

export const TABS = [
  { id: 'setup', label: 'Setup' },
  { id: 'drive', label: 'Drive' },
  { id: 'runs', label: 'Runs' },
  { id: 'learning', label: 'Learning' },
] as const;
export type Tab = (typeof TABS)[number]['id'];

/** The tab in a hash: #/ml-driver/<tab>, Setup by default. */
export function tabOf(hash: string): Tab {
  const m = hash.match(/^#\/ml-driver\/([a-z]+)/);
  return TABS.find((t) => t.id === m?.[1])?.id ?? 'setup';
}

export const tabHref = (t: Tab) => `#/ml-driver/${t}`;

const ASK_KEY = (game: string | null) => `mlsetup.gearbox.${game ?? 'any'}`;

/** An 'ask' item the user ticked by hand counts as done. */
export function effective(item: SetupItem, asked: (key: string) => boolean): ItemState {
  return item.state === 'ask' && asked(item.key) ? 'ok' : item.state;
}

/** For the Setup tab's badge and the Drive tab's reminder: items not done. */
export function openItems(v: SetupView | null, asked: (key: string) => boolean = () => false): SetupItem[] {
  return (v?.items ?? []).filter((i) => effective(i, asked) !== 'ok');
}

export function summaryLine(v: SetupView | null, asked: (key: string) => boolean = () => false): { text: string; tone: 'ok' | 'warn' | 'off' } {
  if (!v) return { text: 'Setup: server not answering', tone: 'off' };
  const open = openItems(v, asked);
  if (!open.length) return { text: 'Setup: all ticked', tone: 'ok' };
  const bad = open.filter((i) => i.state === 'bad');
  if (bad.length) return { text: `Setup: ${bad.map((i) => i.label.toLowerCase()).join(' · ')}`, tone: 'warn' };
  return { text: `Setup: ${open.length} not checked`, tone: 'off' };
}

export const MARK: Record<ItemState, string> = { ok: '✓', bad: '✗', unknown: '?', checking: '…', ask: '?' };

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function send(url: string, body?: unknown): Promise<string | null> {
  try {
    const r = await fetch(url, {
      method: 'POST',
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    return r.ok ? null : (await r.text()) || `HTTP ${r.status}`;
  } catch (e) {
    return String(e);
  }
}

export interface SetupPanel {
  el: HTMLElement;
  /** The last view, and whether an 'ask' item was ticked by hand. */
  last(): SetupView | null;
  asked(key: string): boolean;
  stop(): void;
}

/** The checklist card. `jump(key)` shows the card that fixes an item (bind, calibration). */
export function mlsetupPanel(opts: { jump: (key: 'bound' | 'calibrated') => void; changed: () => void }): SetupPanel {
  const list = el('ul', 'mls-list');
  const err = el('div', 'mld-err');
  const head = el('div', 'mls-head');
  const root = el('div', 'mld-card mls-card',
    el('h2', 'mld-h', 'Checklist'),
    el('p', 'mld-note muted', 'Each step is checked live. In order: pad, then the game; bind once; calibrate once per car; each drive: automatic gearbox and the car in the pits or on the line.'),
    head, list, err);
  let view: SetupView | null = null;
  let stopped = false;
  let shown = '';
  const store = (() => {
    try {
      return window.localStorage;
    } catch {
      return null;
    }
  })();
  const asked = (key: string) => key === 'gearbox' && store?.getItem(ASK_KEY(view?.game ?? null)) === '1';

  const render = () => {
    const v = view;
    const key = JSON.stringify([v, asked('gearbox')]);
    if (key === shown) return;
    shown = key;
    head.textContent = !v ? 'Server not answering.' : v.car ? `Live: ${v.game ?? ''} · ${v.car}` : 'No game live.';
    list.replaceChildren(...(v?.items ?? []).map((it) => {
      const st = effective(it, asked);
      const actions = el('div', 'mls-actions');
      if (it.key === 'pad' && it.state === 'bad' && /No virtual pad/.test(it.detail)) {
        const b = el('button', 'btn', 'Turn the pad on');
        b.addEventListener('click', async () => {
          err.textContent = (await send('/api/mldrive/pad', { on: true })) ?? '';
          void poll();
        });
        actions.append(b);
      }
      if (it.key === 'bound') {
        const b = el('button', 'btn ghost', it.state === 'checking' ? 'Checking…' : 'Check');
        b.disabled = !v?.can_check;
        b.title = v?.can_check ? `Moves the steering through the pad for ${v.check_s} s. Click into the game first.` : 'Car stopped in the pits, pad on, game live.';
        b.addEventListener('click', async () => {
          b.disabled = true;
          err.textContent = (await send('/api/mldrive/setup/bindcheck')) ?? '';
          void poll();
        });
        const go = el('button', 'btn ghost', 'Bind');
        go.addEventListener('click', () => opts.jump('bound'));
        actions.append(b, go);
      }
      if (it.key === 'calibrated' && st !== 'ok') {
        const go = el('button', 'btn ghost', 'Calibrate');
        go.addEventListener('click', () => opts.jump('calibrated'));
        actions.append(go);
      }
      if (it.state === 'ask') {
        const box = el('input') as HTMLInputElement;
        box.type = 'checkbox';
        box.checked = asked(it.key);
        box.addEventListener('change', () => {
          store?.setItem(ASK_KEY(v?.game ?? null), box.checked ? '1' : '0');
          render();
          opts.changed();
        });
        actions.append(el('label', 'mls-ask', box, ' It is on'));
      }
      const li = el('li', `mls-item ${st}`,
        el('span', 'mls-mark', MARK[st]),
        el('div', 'mls-body',
          el('div', 'mls-label', it.label),
          el('div', 'mls-detail', it.detail),
          ...(it.fix && st !== 'ok' ? [el('div', 'mls-fix', it.fix)] : [])),
        actions);
      li.dataset.key = it.key;
      return li;
    }));
  };

  const poll = async () => {
    let v: SetupView | null = null;
    try {
      const r = await fetch('/api/mldrive/setup');
      v = r.ok ? ((await r.json()) as SetupView) : null;
    } catch {
      v = null;
    }
    if (stopped) return;
    view = v;
    render();
    opts.changed();
  };
  void poll();
  const t = setInterval(poll, 1000);
  return {
    el: root,
    last: () => view,
    asked,
    stop() {
      stopped = true;
      clearInterval(t);
    },
  };
}
