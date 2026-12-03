// Brake temperatures on the pit wall: one colour scale for every car,
// blue (cold, little bite) → green (working window) → red (overheating, fade).
// Race brakes work roughly 300–600 °C; below ~150 °C they are cold, above
// ~800 °C they fade.

export const BRAKE_COLD_C = 150;
export const BRAKE_WINDOW_C: [number, number] = [300, 600];
export const BRAKE_HOT_C = 800;
/** Top of the gauge. */
export const BRAKE_MAX_C = 1000;

const BLUE = 215, GREEN = 135, RED = 0;

/** Hue for a temperature: blue up to cold, green across the window, red from hot. */
export function brakeHue(c: number): number {
  const [lo, hi] = BRAKE_WINDOW_C;
  if (!(c > BRAKE_COLD_C)) return BLUE;
  if (c < lo) return BLUE + ((GREEN - BLUE) * (c - BRAKE_COLD_C)) / (lo - BRAKE_COLD_C);
  if (c <= hi) return GREEN;
  if (c < BRAKE_HOT_C) return GREEN + ((RED - GREEN) * (c - hi)) / (BRAKE_HOT_C - hi);
  return RED;
}

export function brakeColor(c: number, alpha = 1): string {
  return `hsla(${brakeHue(c).toFixed(0)}, 80%, 55%, ${alpha})`;
}

export function brakeState(c: number): 'cold' | 'warming' | 'ok' | 'hot' | 'fade' {
  const [lo, hi] = BRAKE_WINDOW_C;
  return c < BRAKE_COLD_C ? 'cold' : c < lo ? 'warming' : c <= hi ? 'ok' : c < BRAKE_HOT_C ? 'hot' : 'fade';
}

/** Gauge fill, 0..1. */
export const brakeFill = (c: number) => Math.min(1, Math.max(0, c / BRAKE_MAX_C));
