// The paint's detail texture in the 3D view (crates/server/src/liverydetail.rs):
// AC multiplies the paint by it where the paint's alpha lets it through,
// colour = paint * mix(detail, 1, alpha). Many cars colour their skins there
// (the M4's yellow metal_detail.dds), so the view applies the same multiply
// with the detail the installed skin will wear: a wrong colour shows here
// before it shows in the game.

/** What the server says about the paint's detail on a base skin. */
export interface DetailInfo {
  detail: { texture: string; mult: number } | null;
  /** The livery gets a neutral copy (the base's is tinted). */
  neutral: boolean;
  /** The paint's alpha where a layer's finish is "as the base skin". */
  alpha: number;
}

/** What the 3D view needs to draw the detail. */
export interface DetailLook {
  img: HTMLImageElement;
  /** Tiles over the paint (detailUVMultiplier). */
  mult: number;
  /** The paint's alpha for "as the base skin". */
  alpha: number;
  neutral: boolean;
}

/**
 * How much of the detail a finish-mask pixel shows, 0..1: 1 - the paint's
 * alpha the server writes (liveryfinish.rs apply_alpha: R gloss and G matte
 * 255, B metallic 0, the rest the base's `common`).
 */
export function detailWeight(r: number, g: number, b: number, common: number): number {
  let w = [r / 255, g / 255, b / 255];
  const s = w[0] + w[1] + w[2];
  if (s > 1) w = w.map((v) => v / s);
  const inherit = Math.max(0, 1 - w[0] - w[1] - w[2]);
  const a = Math.min(255, Math.max(0, Math.round(inherit * common + w[0] * 255 + w[1] * 255)));
  return 1 - a / 255;
}

/** The weights as a canvas (R = weight): from the finish mask, or one pixel of the base's when there is none. */
export function weightCanvas(mask: HTMLCanvasElement | null, common: number): HTMLCanvasElement {
  const c = document.createElement('canvas');
  if (!mask) {
    c.width = c.height = 1;
    const x = c.getContext('2d')!;
    const v = Math.round(detailWeight(0, 0, 0, common) * 255);
    x.fillStyle = `rgb(${v},${v},${v})`;
    x.fillRect(0, 0, 1, 1);
    return c;
  }
  c.width = mask.width;
  c.height = mask.height;
  const x = c.getContext('2d', { willReadFrequently: true })!;
  const d = mask.getContext('2d', { willReadFrequently: true })!.getImageData(0, 0, mask.width, mask.height);
  for (let i = 0; i < d.data.length; i += 4) {
    const v = Math.round(detailWeight(d.data[i], d.data[i + 1], d.data[i + 2], common) * 255);
    d.data[i] = d.data[i + 1] = d.data[i + 2] = v;
    d.data[i + 3] = 255;
  }
  x.putImageData(d, 0, 0);
  return c;
}

const detailUrl = (car: string, base: string, paint: string, png = false) =>
  `/api/livery/detail/${encodeURIComponent(car)}/${encodeURIComponent(base)}${png ? '/png' : ''}?paint=${encodeURIComponent(paint)}`;

/** The detail a livery on `base` will wear, or null (none, or not readable). */
export async function loadDetail(car: string, base: string, paint: string): Promise<DetailLook | null> {
  try {
    const r = await fetch(detailUrl(car, base, paint));
    if (!r.ok) return null;
    const info = (await r.json()) as DetailInfo;
    if (!info.detail) return null;
    const img = new Image();
    await new Promise<void>((ok, bad) => { img.onload = () => ok(); img.onerror = () => bad(new Error('detail')); img.src = detailUrl(car, base, paint, true); });
    return { img, mult: info.detail.mult, alpha: info.alpha, neutral: info.neutral };
  } catch {
    return null;
  }
}
