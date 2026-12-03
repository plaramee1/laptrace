import { describe, expect, it } from 'vitest';
import { randomTopic, settingsProblem, topicUrl } from './notify';

describe('randomTopic', () => {
  it('is a valid, hard-to-guess topic', () => {
    const t = randomTopic();
    expect(t).toMatch(/^laptrace-[a-z2-9]{16}$/);
    expect(settingsProblem({ server: 'https://ntfy.sh', topic: t })).toBeNull();
    expect(randomTopic()).not.toBe(t);
  });
  it('stays in the alphabet at the edge of the random range', () => {
    expect(randomTopic(() => 0.999999)).toMatch(/^laptrace-9{16}$/);
    expect(randomTopic(() => 0)).toBe('laptrace-aaaaaaaaaaaaaaaa');
  });
});

describe('settingsProblem', () => {
  it('matches the server rules', () => {
    expect(settingsProblem({ server: 'https://ntfy.sh', topic: '' })).toBe('Pick a topic');
    expect(settingsProblem({ server: 'ntfy.sh', topic: 'x' })).toMatch(/Server/);
    expect(settingsProblem({ server: 'https://ntfy.sh', topic: 'a/b' })).toMatch(/Topic/);
    expect(settingsProblem({ server: 'https://ntfy.sh', topic: 'x'.repeat(65) })).toMatch(/Topic/);
    expect(settingsProblem({ server: ' http://box.local:8080 ', topic: ' my_topic-1 ' })).toBeNull();
  });
});

describe('topicUrl', () => {
  it('joins server and topic', () => {
    expect(topicUrl({ server: 'https://ntfy.sh/', topic: 'abc' })).toBe('https://ntfy.sh/abc');
  });
});
