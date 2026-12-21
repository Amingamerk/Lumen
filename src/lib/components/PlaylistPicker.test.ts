import { fireEvent, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import PlaylistPicker from './PlaylistPicker.svelte';

afterEach(() => (document.body.innerHTML = ''));

const playlists = [
  { id: 'a', name: 'Night drive', trackCount: 3, importedFrom: null },
  { id: 'b', name: 'Focus', trackCount: 1, importedFrom: null },
];

function open() {
  const opener = document.createElement('button');
  document.body.append(opener);
  opener.focus();
  const onclose = vi.fn();
  const view = render(PlaylistPicker, {
    title: 'Low Tide',
    playlists,
    onchoose: vi.fn(),
    oncreate: vi.fn(),
    onclose,
  } as never);
  return { opener, onclose, ...view };
}

describe('PlaylistPicker', () => {
  it('lists an imported playlist too', () => {
    const view = render(PlaylistPicker, {
      title: 'Low Tide',
      playlists: [...playlists, { id: 'c', name: 'Road trip', trackCount: 9, importedFrom: 'spotify' }],
      onchoose: vi.fn(),
      oncreate: vi.fn(),
      onclose: vi.fn(),
    } as never);

    expect(view.getByRole('button', { name: /Road trip/ })).toBeTruthy();
  });
});

describe('PlaylistPicker focus', () => {
  it('takes the focus in and keeps Tab inside', async () => {
    const { getByRole, getByLabelText } = open();
    const close = getByRole('button', { name: 'Close' });
    expect(document.activeElement).toBe(close);

    // The submit is disabled, so the name input is the last stop.
    const input = getByLabelText('Name of a new playlist');
    await fireEvent.keyDown(close, { key: 'Tab', shiftKey: true });
    expect(document.activeElement).toBe(input);

    input.focus();
    await fireEvent.keyDown(input, { key: 'Tab' });
    expect(document.activeElement).toBe(close);
  });

  it('closes on Escape and gives the focus back to the opener', async () => {
    const { getByRole, onclose, opener, unmount } = open();
    await fireEvent.keyDown(getByRole('dialog'), { key: 'Escape' });
    expect(onclose).toHaveBeenCalledOnce();
    unmount();
    expect(document.activeElement).toBe(opener);
  });
});
