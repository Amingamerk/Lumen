import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { snippet } from '../../testing/snippet';
import Tooltip from './Tooltip.svelte';

function open() {
  render(Tooltip, { label: 'Back', children: snippet('<button>Go</button>') });
  return screen.getByRole('button').parentElement as HTMLElement;
}

const shown = () => screen.queryByRole('tooltip')?.textContent ?? null;

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe('Tooltip', () => {
  it('shows after a moment of hovering and goes when the pointer leaves', async () => {
    const anchor = open();

    await fireEvent.pointerEnter(anchor);
    expect(shown()).toBeNull();
    vi.advanceTimersByTime(500);
    await tick();
    expect(shown()).toBe('Back');

    await fireEvent.pointerLeave(anchor);
    expect(shown()).toBeNull();
  });

  it('does not show for a hover that was over at once', async () => {
    const anchor = open();

    await fireEvent.pointerEnter(anchor);
    await fireEvent.pointerLeave(anchor);
    vi.advanceTimersByTime(1000);
    await tick();

    expect(shown()).toBeNull();
  });

  it('shows at once for the keyboard focus, and Escape hides it', async () => {
    const anchor = open();
    const button = screen.getByRole('button');
    vi.spyOn(button, 'matches').mockImplementation(() => true);

    await fireEvent.focusIn(button);
    expect(shown()).toBe('Back');
    await fireEvent.keyDown(anchor, { key: 'Escape' });

    expect(shown()).toBeNull();
  });

  it('stays away for the focus a click leaves', async () => {
    open();
    const button = screen.getByRole('button');
    vi.spyOn(button, 'matches').mockImplementation(() => false);

    await fireEvent.focusIn(button);

    expect(shown()).toBeNull();
  });
});
