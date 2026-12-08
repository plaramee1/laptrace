// Recordings whose picture froze (crates/server/src/vidcheck.rs) and the
// "screen kept on" hold (awake.rs), for #/video. The screen going to sleep
// during an unattended recording left OBS repeating one frame; the server
// now keeps it on, and flags any recording where it froze anyway.

import './vidfrozen.css';

export interface VidCheck {
  frozen: boolean;
  /** Seconds into the file where the picture stopped changing. */
  frozen_from_s: number | null;
  bpp: number | null;
  mbps: number | null;
  by: 'frames' | 'bitrate' | 'none' | string;
}

export interface AwakeStatus { held: boolean; why: string | null; how: string | null; error: string | null }

function mmss(s: number): string {
  const t = Math.round(s);
  const h = Math.floor(t / 3600), m = Math.floor((t % 3600) / 60), sec = t % 60;
  return h ? `${h}:${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}` : `${m}:${String(sec).padStart(2, '0')}`;
}

/** The chip on a frozen recording, or null. */
export function frozenChip(c: VidCheck | null | undefined): { text: string; title: string } | null {
  if (!c?.frozen) return null;
  const from = c.frozen_from_s && c.frozen_from_s > 1 ? `from ${mmss(c.frozen_from_s)}` : 'the whole recording';
  const why = c.by === 'bitrate' ? 'the video bitrate is that of a still picture' : 'sampled frames are identical';
  const rate = c.mbps != null ? ` (${c.mbps} Mb/s)` : '';
  return { text: 'picture froze (screen was off?)', title: `Picture froze ${from}: ${why}${rate}. The screen probably went to sleep; keep "Keep the screen on while recording" on in Settings → Video.` };
}

/** Added to the OBS status line. */
export function awakeNote(a: AwakeStatus | null | undefined): string {
  if (!a) return '';
  if (a.held) return ` · screen kept on${a.why && a.why !== 'recording' ? ` (${a.why})` : ''}`;
  if (a.error) return ' · could not keep the screen on';
  return '';
}

export function frozenEl(c: VidCheck | null | undefined): HTMLElement | null {
  const f = frozenChip(c);
  if (!f) return null;
  const s = document.createElement('span');
  s.className = 'chip warn vid-frozen';
  s.textContent = f.text;
  s.title = f.title;
  return s;
}
