import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { snippet } from '../../testing/snippet';
import IconButton from './IconButton.svelte';

const icon = snippet('<svg aria-hidden="true"></svg>');

describe('IconButton', () => {
  it('is named by its label and presses', async () => {
    const onclick = vi.fn();
    render(IconButton, { label: 'Go back', children: icon, onclick });

    await fireEvent.click(screen.getByRole('button', { name: 'Go back' }));

    expect(onclick).toHaveBeenCalledOnce();
  });

  it.each([true, 'true' as const])('does nothing while aria-disabled is %s', async (off) => {
    const onclick = vi.fn();
    render(IconButton, { label: 'Go back', children: icon, onclick, 'aria-disabled': off });
    const button = screen.getByRole('button');

    await fireEvent.click(button);

    expect(onclick).not.toHaveBeenCalled();
    // Still reachable: it only says that it does nothing.
    expect(button.getAttribute('aria-disabled')).toBe('true');
    expect(button.hasAttribute('disabled')).toBe(false);
  });

  it('takes a variant and a size', () => {
    render(IconButton, { label: 'Play', variant: 'accent', size: 'lg', children: icon });
    const button = screen.getByRole('button');

    expect(button.className).toContain('icon-btn-accent');
    expect(button.className).toContain('icon-btn-lg');
  });
});
