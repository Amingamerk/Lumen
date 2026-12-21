import { describe, expect, it } from 'vitest';
import { stageWords } from './loading';

describe('stageWords', () => {
  it('returns words for each loading stage when status is loading', () => {
    expect(stageWords('loading', { stage: 'resolving' })).toBe('Resolving…');
    expect(stageWords('loading', { stage: 'waiting', readyAtMs: 1234 })).toBe('Almost ready…');
    expect(stageWords('loading', { stage: 'opening' })).toBe('Buffering…');
  });

  it('returns undefined when not loading or when stage is missing', () => {
    expect(stageWords('playing', { stage: 'resolving' })).toBeUndefined();
    expect(stageWords('paused', { stage: 'opening' })).toBeUndefined();
    expect(stageWords('loading', null)).toBeUndefined();
    expect(stageWords('loading', undefined)).toBeUndefined();
  });
});
