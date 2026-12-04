import { describe, expect, it } from 'vitest';
import { gameWarning, noTelemetryNotice, type BridgeAnswer, type BridgeGame } from './bridgecheck';

const game = (g: 'acc' | 'rally', warning: string | null): BridgeGame => ({
  game: g, label: g === 'acc' ? 'ACC' : 'AC Rally', app: '1', prefix: true, bridge_installed: true, options: null, steam_read: true,
  bridge: !warning, line: `PROTON_REMOTE_DEBUG_CMD='x --game ${g}' %command%`, warning, link: `#/${g}/launch`,
});
const answer = (over: Partial<BridgeAnswer> = {}): BridgeAnswer => ({ games: [game('acc', 'ACC: no bridge'), game('rally', null)], running: null, packet_age_s: null, no_telemetry: null, ...over });

describe('launch warning', () => {
  it('gives the line for a game whose options lack the bridge', () => {
    expect(gameWarning(answer(), 'acc')).toEqual({ text: 'ACC: no bridge', line: "PROTON_REMOTE_DEBUG_CMD='x --game acc' %command%" });
  });
  it('is silent when wired, unknown, or the server did not answer', () => {
    expect(gameWarning(answer(), 'rally')).toBeNull();
    expect(gameWarning(answer(), 'evo')).toBeNull();
    expect(gameWarning(null, 'acc')).toBeNull();
  });
});

describe('pit wall notice', () => {
  it('names the game and the fix page', () => {
    const n = noTelemetryNotice(answer({ no_telemetry: { game: 'acc', label: 'ACC', seconds: 40, message: 'game running, no telemetry: bridge not started', link: '#/acc/launch' } }));
    expect(n).toEqual({ text: 'ACC: game running, no telemetry: bridge not started', href: '#/acc/launch', label: 'How to fix' });
  });
  it('handles two-word game names', () => {
    const n = noTelemetryNotice(answer({ no_telemetry: { game: 'rally', label: 'AC Rally', seconds: 40, message: 'game running, no telemetry: bridge not started', link: '#/rally/launch' } }));
    expect(n?.text).toBe('AC Rally: game running, no telemetry: bridge not started');
  });
  it('is null while telemetry flows', () => {
    expect(noTelemetryNotice(answer())).toBeNull();
    expect(noTelemetryNotice(null)).toBeNull();
  });
});
