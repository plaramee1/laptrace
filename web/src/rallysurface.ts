// AC Rally stage surface (#76): gravel / tarmac / snow as the game's own road
// materials say (crates/server/src/rallysurface.rs), on the Stages page and the
// launcher. A surface from laptrace's table (no manifest) is marked as such; a
// recorded stage that matches no location says "unknown".

import './rallysurface.css';

export interface Surface { surface: string; mix?: string | null; from?: string }

/** "gravel", "gravel + tarmac", "unknown". */
export const surfaceText = (s: Surface): string => (s.mix ? `${s.surface} + ${s.mix}` : s.surface);

/** Where the surface comes from, for the tooltip. */
export function surfaceTitle(s: Surface): string {
  if (s.from === 'game') return s.mix ? `From the game's road materials: mostly ${s.surface}, some ${s.mix}` : "From the game's road materials";
  if (s.from === 'table') return "From laptrace's table (the real event's), not read from the game";
  return 'This stage name matches no AC Rally location: surface unknown';
}

/** The chip's classes: the launcher's rl-surf colours, table and unknown marks. */
export const surfaceClass = (s: Surface): string =>
  `evo-tag rl-surf rl-surf-${s.surface.replace(/[^a-z]/g, '')}${s.from === 'table' ? ' rs-table' : ''}${s.surface === 'unknown' ? ' rs-unknown' : ''}`;

/** A surface chip; "?" after a surface from laptrace's table. */
export function surfaceTag(s: Surface): HTMLElement {
  const span = document.createElement('span');
  span.className = surfaceClass(s);
  span.textContent = surfaceText(s) + (s.from === 'table' ? '?' : '');
  span.title = surfaceTitle(s);
  return span;
}
