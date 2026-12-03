import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import QueueButtons from './QueueButtons.svelte';

function open() {
  const onqueue = vi.fn();
  render(QueueButtons, { title: 'Harbor Lights', onqueue });
  const playNext = () => screen.getByRole<HTMLButtonElement>('button', { name: /to play next$/ });
  const addLast = () => screen.getByRole<HTMLButtonElement>('button', { name: /to the queue$/ });
  return { onqueue, playNext, addLast };
}

describe('QueueButtons', () => {
  it('offers both places in the queue, named after the song', () => {
    const { playNext, addLast } = open();

    expect(playNext().title).toBe('Play next');
    expect(addLast().title).toBe('Add to queue');
  });

  it('queues the song to play next', async () => {
    const { onqueue, playNext } = open();

    await fireEvent.click(playNext());

    expect(onqueue).toHaveBeenCalledTimes(1);
    expect(onqueue).toHaveBeenCalledWith('next');
  });

  it('adds the song to the end of the queue', async () => {
    const { onqueue, addLast } = open();

    await fireEvent.click(addLast());

    expect(onqueue).toHaveBeenCalledTimes(1);
    expect(onqueue).toHaveBeenCalledWith('last');
  });

  it('drops the focus a pointer click leaves, so Space stays play/pause', async () => {
    const { playNext } = open();
    playNext().focus();

    await fireEvent.click(playNext(), { detail: 1 });

    expect(document.activeElement).not.toBe(playNext());
  });

  it('keeps the focus when activated from the keyboard', async () => {
    const { playNext } = open();
    playNext().focus();

    await fireEvent.click(playNext(), { detail: 0 });

    expect(document.activeElement).toBe(playNext());
  });
});
