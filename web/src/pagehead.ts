// One page header for every page (#108): breadcrumbs on deep pages, a title,
// a subtitle and the page's actions on the right. Styles in theme.css (.pg-*).

export interface Crumb { label: string; href?: string }

export interface PageHead {
  title: string | Node;
  sub?: Array<string | Node> | string | Node;
  crumbs?: Crumb[];
  actions?: Array<Node | string>;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

/** Breadcrumbs: every crumb but the last is a link. */
export function crumbs(list: Crumb[]): HTMLElement {
  const nav = el('nav', 'crumbs');
  nav.setAttribute('aria-label', 'Breadcrumb');
  list.forEach((c, i) => {
    if (i) nav.append(el('span', 'sep', '›'));
    if (c.href && i < list.length - 1) {
      const a = el('a', '', c.label);
      a.href = c.href;
      nav.append(a);
    } else nav.append(el('span', 'here', c.label));
  });
  return nav;
}

export function pageHead(h: PageHead): HTMLElement {
  const titles = el('div', 'pg-titles');
  if (h.crumbs?.length) titles.append(crumbs(h.crumbs));
  titles.append(el('h1', 'pg-title', h.title));
  const sub = h.sub == null ? [] : Array.isArray(h.sub) ? h.sub : [h.sub];
  if (sub.length) titles.append(el('div', 'pg-sub', ...sub));
  const head = el('header', 'pg-head', titles);
  const actions = (h.actions ?? []).filter((a) => a !== '');
  if (actions.length) head.append(el('div', 'pg-actions', ...actions));
  return head;
}
