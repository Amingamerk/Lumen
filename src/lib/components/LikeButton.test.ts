import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import LikeButton from './LikeButton.svelte';

function open(liked = false) {
  const ontoggle = vi.fn();
  render(LikeButton, { liked, title: 'Harbor Lights', ontoggle });
  const button = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Like Harbor Lights' });
  return { ontoggle, button };
}

describe('LikeButton', () => {
  it('names the heart after the song and shows it unpressed', () => {
    const { button } = open(false);

    expect(button().getAttribute('aria-pressed')).toBe('false');
  });

  it('shows a liked song as pressed', () => {
    const { button } = open(true);

    expect(button().getAttribute('aria-pressed')).toBe('true');
  });

  it('toggles once when clicked', async () => {
    const { button, ontoggle } = open(false);

    await fireEvent.click(button());

    expect(ontoggle).toHaveBeenCalledTimes(1);
  });

  it('drops the focus a pointer click leaves, so Space stays play/pause', async () => {
    const { button } = open(false);
    button().focus();

    await fireEvent.click(button(), { detail: 1 });

    expect(document.activeElement).not.toBe(button());
  });

  it('keeps the focus when activated from the keyboard', async () => {
    const { button } = open(false);
    button().focus();

    await fireEvent.click(button(), { detail: 0 });

    expect(document.activeElement).toBe(button());
  });
});
