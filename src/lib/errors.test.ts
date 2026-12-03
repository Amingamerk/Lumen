import { describe, expect, it } from 'vitest';
import { describeError, setFailure, type FailureState } from './errors';

function freshState(): FailureState {
  return { error: null, failedAt: 0 };
}

describe('describeError', () => {
  it.each([
    [new Error('boom'), 'boom'],
    ['oops', 'oops'],
    [42, '42'],
    [true, 'true'],
    [null, 'null'],
    [undefined, 'undefined'],
    [{}, '[object Object]'],
  ])('writes %j as %s', (error, shown) => {
    expect(describeError(error)).toBe(shown);
  });
});

describe('setFailure', () => {
  it('stores the message and an increasing failure number on the state', () => {
    const state = freshState();
    const first = setFailure(state, new Error('first'));
    const second = setFailure(state, new Error('second'));

    expect(first).toEqual({ error: 'first', failedAt: expect.any(Number) });
    expect(second).toEqual({ error: 'second', failedAt: expect.any(Number) });
    expect(second.failedAt).toBe(first.failedAt + 1);
    expect(state).toEqual({ error: 'second', failedAt: second.failedAt });
  });

  it('records a repeated failure with a new number instead of keeping the first', () => {
    const state = freshState();
    const first = setFailure(state, new Error('again'));
    const repeated = setFailure(state, new Error('again'));

    expect(repeated.failedAt).toBeGreaterThan(first.failedAt);
    expect(state.error).toBe('again');
  });

  it('turns any failure value into a string message', () => {
    const state = freshState();
    const failure = setFailure(state, 42);

    expect(failure.error).toBe('42');
    expect(state.error).toBe('42');
  });

  it('keeps one increasing sequence across unrelated states', () => {
    const one = freshState();
    const two = freshState();

    setFailure(one, new Error('a'));
    const first = setFailure(two, new Error('b'));
    const second = setFailure(one, new Error('c'));

    expect(first.failedAt).toBeGreaterThan(0);
    expect(second.failedAt).toBe(first.failedAt + 1);
  });
});
