// The pace-note call grammar for the editor's quick-pick chips (#344). It
// mirrors the server's recce.rs (parse + render), so a call built from chips,
// typed, generated or said in a recce reads the same:
// "double caution left 4 long tightens over crest don't cut keep in narrows into, 100".

export interface Call {
  caution: 0 | 1 | 2;
  dir?: 'left' | 'right';
  sev?: number;
  hairpin: boolean;
  long: boolean;
  shape?: 'tightens' | 'opens';
  crest: boolean;
  jump: boolean;
  dontCut: boolean;
  keep?: 'keep in' | 'keep out';
  extra: string[];
  into: boolean;
  dist?: number;
}

const FILLER = new Set(['and', 'the', 'then', 'uh', 'um', 'a', 'er', 'okay', 'ok']);

const empty = (): Call => ({ caution: 0, hairpin: false, long: false, crest: false, jump: false, dontCut: false, extra: [], into: false });

/** Take a call apart (typed or generated text). */
export function parseCall(text: string): Call {
  const t = text.toLowerCase().replace(/[’`]/g, "'").replace(/[^a-z0-9']+/g, ' ').trim().split(/\s+/).filter(Boolean);
  const c = empty();
  const isDir = (w?: string) => w === 'left' || w === 'right';
  for (let i = 0; i < t.length; i++) {
    const w = t[i];
    if (/^\d+$/.test(w)) {
      const v = Number(w);
      const byDir = isDir(t[i + 1]) || isDir(t[i - 1]);
      if (v >= 1 && v <= 6 && c.sev == null && byDir) c.sev = v;
      else if (v >= 10) c.dist = v;
      else if (c.sev == null && v >= 1 && v <= 6) c.sev = v;
      else c.extra.push(w);
    } else if (isDir(w)) c.dir = w as 'left' | 'right';
    else if ((w === 'double' || w === 'doubles') && t[i + 1] === 'caution') { c.caution = 2; i++; }
    else if (w === 'caution') c.caution = c.caution === 2 ? 2 : 1;
    else if (w === 'hairpin' || w === 'hairpins') c.hairpin = true;
    else if (w === 'long') c.long = true;
    else if (['tightens', 'tighten', 'tightening', 'tight'].includes(w)) c.shape = 'tightens';
    else if (['opens', 'open', 'opening'].includes(w)) c.shape = 'opens';
    else if (w === 'over' && (t[i + 1] === 'crest' || t[i + 1] === 'jump')) continue;
    else if (w === 'crest' || w === 'crests') c.crest = true;
    else if (w === 'jump' || w === 'jumps') c.jump = true;
    else if (["don't", 'dont', 'do', 'no'].includes(w) && (t[i + 1] === 'cut' || (t[i + 1] === 'not' && t[i + 2] === 'cut'))) { c.dontCut = true; i += t[i + 1] === 'cut' ? 1 : 2; }
    else if (w === 'keep' && (t[i + 1] === 'in' || t[i + 1] === 'inside')) { c.keep = 'keep in'; i++; }
    else if (w === 'keep' && (t[i + 1] === 'out' || t[i + 1] === 'outside')) { c.keep = 'keep out'; i++; }
    else if (w === 'into') c.into = true;
    else if (!FILLER.has(w)) c.extra.push(w);
  }
  return c;
}

export const isCorner = (c: Call) => c.dir != null || c.hairpin;

export function callKind(c: Call): string {
  return isCorner(c) ? 'corner' : c.jump ? 'jump' : c.crest ? 'crest' : 'note';
}

/** In the generated notes' order. */
export function renderCall(c: Call): string {
  const ws: string[] = [];
  if (c.caution === 1) ws.push('caution');
  if (c.caution === 2) ws.push('double caution');
  if (c.hairpin) { ws.push('hairpin'); if (c.dir) ws.push(c.dir); }
  else if (c.dir) { ws.push(c.dir); if (c.sev != null) ws.push(String(c.sev)); }
  else if (c.sev != null) ws.push(String(c.sev));
  if (!isCorner(c)) { if (c.jump) ws.push('jump'); else if (c.crest) ws.push('crest'); }
  if (c.long) ws.push('long');
  if (c.shape) ws.push(c.shape);
  if (isCorner(c) && (c.crest || c.jump)) ws.push(c.jump ? 'over jump' : 'over crest');
  if (c.dontCut) ws.push("don't cut");
  if (c.keep) ws.push(c.keep);
  ws.push(...c.extra);
  if (c.into) ws.push('into');
  const text = ws.join(' ');
  return c.dist != null ? (text ? `${text}, ${c.dist}` : String(c.dist)) : text;
}

// ------------------------------------------------------------------ chips

export interface Chip { id: string; label: string; title?: string }

/** The quick picks, in rows: corner, what to watch, link to the next. */
export const CHIP_ROWS: Chip[][] = [
  [
    { id: 'left', label: 'left' }, { id: 'right', label: 'right' },
    ...[1, 2, 3, 4, 5, 6].map((n) => ({ id: `sev${n}`, label: String(n), title: n === 1 ? 'Slowest' : n === 6 ? 'Nearly flat' : undefined })),
    { id: 'hairpin', label: 'hairpin' }, { id: 'long', label: 'long' }, { id: 'tightens', label: 'tightens' }, { id: 'opens', label: 'opens' },
  ],
  [
    { id: 'caution', label: 'caution' }, { id: 'double caution', label: 'double caution' }, { id: "don't cut", label: "don't cut" },
    { id: 'keep in', label: 'keep in' }, { id: 'keep out', label: 'keep out' }, { id: 'crest', label: 'over crest', title: 'A crest: "over crest" on a corner' },
    { id: 'jump', label: 'jump', title: 'A jump: "over jump" on a corner' },
  ],
  [{ id: 'into', label: 'into', title: 'The next note comes straight after' }, ...[30, 50, 70, 100, 150, 200, 300].map((d) => ({ id: `d${d}`, label: String(d), title: `${d} m to the next note` }))],
];

/** Is this chip part of the call? */
export function chipOn(c: Call, id: string): boolean {
  switch (id) {
    case 'left': case 'right': return c.dir === id;
    case 'hairpin': return c.hairpin;
    case 'long': return c.long;
    case 'tightens': case 'opens': return c.shape === id;
    case 'caution': return c.caution === 1;
    case 'double caution': return c.caution === 2;
    case "don't cut": return c.dontCut;
    case 'keep in': case 'keep out': return c.keep === id;
    case 'crest': return c.crest;
    case 'jump': return c.jump;
    case 'into': return c.into;
  }
  if (id.startsWith('sev')) return c.sev === Number(id.slice(3));
  if (id.startsWith('d')) return c.dist === Number(id.slice(1));
  return false;
}

/** Click a chip: on if off, off if on; one of each pair (left/right, caution/double, keep in/out,
 * tightens/opens, a severity, into or a distance). */
export function toggleChip(c0: Call, id: string): Call {
  const c: Call = { ...c0, extra: [...c0.extra] };
  const on = chipOn(c0, id);
  switch (id) {
    case 'left': case 'right': c.dir = on ? undefined : id; break;
    case 'hairpin': c.hairpin = !on; if (!on) c.sev = undefined; break;
    case 'long': c.long = !on; break;
    case 'tightens': case 'opens': c.shape = on ? undefined : id; break;
    case 'caution': c.caution = on ? 0 : 1; break;
    case 'double caution': c.caution = on ? 0 : 2; break;
    case "don't cut": c.dontCut = !on; break;
    case 'keep in': case 'keep out': c.keep = on ? undefined : id; break;
    case 'crest': c.crest = !on; if (!on) c.jump = false; break;
    case 'jump': c.jump = !on; if (!on) c.crest = false; break;
    case 'into': c.into = !on; if (!on) c.dist = undefined; break;
    default:
      if (id.startsWith('sev')) { c.sev = on ? undefined : Number(id.slice(3)); if (!on) c.hairpin = false; }
      else if (id.startsWith('d')) { c.dist = on ? undefined : Number(id.slice(1)); if (!on) c.into = false; }
  }
  return c;
}

/** A note's text after clicking a chip. */
export const applyChip = (text: string, id: string) => renderCall(toggleChip(parseCall(text), id));
