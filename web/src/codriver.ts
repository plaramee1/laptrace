// The co-driver (#76) on the pit wall's play queue: its calls go ahead of the
// engineer's messages (a late pace note is worse than a late lap time), behind
// the spotter. The calls themselves are made by the server (codriver.rs).

export const isCodriver = (m: { kind: string } | null | undefined) => m?.kind === 'codriver';

/** Move co-driver calls ahead of every other message but the spotter's, keeping their order. */
export function codriverFirst<T extends { kind: string }>(q: T[]): T[] {
  const spot = q.filter((m) => m.kind === 'spotter');
  const cd = q.filter(isCodriver);
  return [...spot, ...cd, ...q.filter((m) => m.kind !== 'spotter' && !isCodriver(m))];
}
