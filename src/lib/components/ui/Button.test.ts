import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { snippet } from '../../testing/snippet';
import Button from './Button.svelte';

const text = snippet('<span>Play all</span>');

describe('Button', () => {
  it('is a plain button that never submits a form by itself', () => {
    render(Button, { children: text });
    const button = screen.getByRole<HTMLButtonElement>('button', { name: 'Play all' });

    expect(button.type).toBe('button');
    expect(button.className).toContain('btn-secondary');
    expect(button.className).toContain('btn-md');
  });

  it('takes a variant, a size, extra classes and other button attributes', () => {
    render(Button, {
      children: text,
      variant: 'primary',
      size: 'sm',
      class: 'mt-4',
      type: 'submit',
      disabled: true,
    });
    const button = screen.getByRole<HTMLButtonElement>('button');

    expect(button.className).toContain('btn-primary');
    expect(button.className).toContain('btn-sm');
    expect(button.className).toContain('mt-4');
    expect(button.type).toBe('submit');
    expect(button.disabled).toBe(true);
  });

  it('drops the focus after a mouse click and keeps it after a key press', async () => {
    const onclick = vi.fn();
    render(Button, { children: text, onclick });
    const button = screen.getByRole('button');

    button.focus();
    await fireEvent.click(button, { detail: 1 });
    expect(document.activeElement).not.toBe(button);

    button.focus();
    await fireEvent.click(button, { detail: 0 });
    expect(document.activeElement).toBe(button);
    expect(onclick).toHaveBeenCalledTimes(2);
  });
});
