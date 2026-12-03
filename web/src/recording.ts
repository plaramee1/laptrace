// Recording chip on the pit wall (#66): shows whether laps are being recorded,
// and why not (paused by hand, or an EVO session type such as free roam). A
// click pauses or resumes recording; live data keeps flowing either way.

import './recording.css';

export interface RecState { paused: boolean; reason: string | null }

/** Label and tone for the chip. */
export function chipFor(reason: string | null | undefined, paused: boolean): { text: string; cls: string; title: string } {
  if (paused) return { text: '⏸ Recording paused', cls: 'rec-off', title: 'Laps are not saved. Click to resume recording.' };
  if (reason) return { text: `⏸ ${reason.replace(/^Not recording: /, 'Not recording: ')}`, cls: 'rec-auto', title: 'Laps are not saved in this session type. Click to pause by hand as well.' };
  return { text: '● REC', cls: 'rec-on', title: 'Laps and sessions are being saved. Click to pause.' };
}

export function mountRecording(host: HTMLElement): (reason: string | null | undefined) => void {
  let paused = false;
  let reason: string | null | undefined = null;
  const btn = document.createElement('button');
  btn.className = 'rec-chip';
  host.append(btn);
  const draw = () => {
    const c = chipFor(paused ? null : reason, paused);
    btn.textContent = c.text;
    btn.title = c.title;
    btn.className = `rec-chip ${c.cls}`;
  };
  fetch('/api/recording').then((r) => r.json()).then((s: RecState) => { paused = s.paused; draw(); }).catch(() => {});
  btn.addEventListener('click', async () => {
    const r = await fetch('/api/recording', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ paused: !paused }) });
    if (r.ok) { paused = ((await r.json()) as RecState).paused; draw(); }
  });
  draw();
  return (r) => {
    const auto = r === 'Recording paused' ? null : r;
    if (auto !== reason) { reason = auto; draw(); }
  };
}
