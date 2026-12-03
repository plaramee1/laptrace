// Weekly challenge page (#282 follow-up): Achievements ▸ Weekly challenge.
// The same card Home shows (challenge.ts), on its own page, past weeks open.

import { homeChallenge } from './challenge';
import { pageHead } from './pagehead';

export const CHALLENGE_HASH = '#/challenge';

export function showChallenge(app: HTMLElement): void {
  const card = homeChallenge();
  // Past weeks start open here; on Home they stay folded.
  new MutationObserver(() => card.querySelector('details.ch-past')?.setAttribute('open', '')).observe(card, { childList: true, subtree: true });
  app.replaceChildren(pageHead({ title: 'Weekly challenge', sub: 'One car and track a week, picked from what you drive, with a target a little under your PB. Also on Home and in the launcher rows.' }), card);
}
