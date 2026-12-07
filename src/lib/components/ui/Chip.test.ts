import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { snippet } from '../../testing/snippet';
import Chip from './Chip.svelte';

const text = snippet('<span>Songs</span>');

describe('Chip', () => {
  it('is a radio of its group when it has a name', async () => {
    const onselect = vi.fn();
    render(Chip, { name: 'type', value: 'songs', selected: false, onselect, children: text });
    const radio = screen.getByRole<HTMLInputElement>('radio', { name: 'Songs' });

    expect(radio.name).toBe('type');
    expect(radio.checked).toBe(false);
    await fireEvent.click(radio);

    expect(onselect).toHaveBeenCalledOnce();
  });

  it('is a button that is pressed or not without a name', async () => {
    const onselect = vi.fn();
    render(Chip, { selected: true, onselect, children: text });
    const button = screen.getByRole('button', { name: 'Songs' });

    expect(button.getAttribute('aria-pressed')).toBe('true');
    await fireEvent.click(button);

    expect(onselect).toHaveBeenCalledOnce();
  });
});
