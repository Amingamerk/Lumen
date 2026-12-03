import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import RadioButton from './RadioButton.svelte';

function open() {
  const onstart = vi.fn();
  render(RadioButton, { title: 'Harbor Lights', onstart });
  const button = () =>
    screen.getByRole<HTMLButtonElement>('button', { name: 'Start radio from Harbor Lights' });
  return { onstart, button };
}

describe('RadioButton', () => {
  it('names the button for the song and explains what it does', () => {
    const { button } = open();

    expect(button().title).toBe('Start radio');
  });

  it('starts the radio once when clicked', async () => {
    const { button, onstart } = open();

    await fireEvent.click(button());

    expect(onstart).toHaveBeenCalledTimes(1);
  });

  it('drops the focus a pointer click leaves, so Space stays play/pause', async () => {
    const { button } = open();
    button().focus();

    await fireEvent.click(button(), { detail: 1 });

    expect(document.activeElement).not.toBe(button());
  });

  it('keeps the focus when activated from the keyboard', async () => {
    const { button } = open();
    button().focus();

    await fireEvent.click(button(), { detail: 0 });

    expect(document.activeElement).toBe(button());
  });
});
