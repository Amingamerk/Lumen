import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import NowPlayingBackdrop from './NowPlayingBackdrop.svelte';

const backdrop = () => screen.getByTestId('now-playing-backdrop');

describe('the Now Playing backdrop', () => {
  it('paints the song\'s 64px thumbnail, and nothing for a song without art', async () => {
    const { rerender } = render(NowPlayingBackdrop, { artId: 'a b' });
    expect(backdrop().querySelector('img[src$="/art/64/a%20b"]')).toBeTruthy();
    expect(backdrop().getAttribute('aria-hidden')).toBe('true');

    await rerender({ artId: null });
    expect(backdrop().querySelector('img')).toBeNull();
  });

  it('stands still in the mini player and while the window is hidden, and drifts otherwise', async () => {
    const { rerender } = render(NowPlayingBackdrop, { artId: 'a' });
    expect(backdrop().classList.contains('paused')).toBe(false);

    await rerender({ artId: 'a', mini: true });
    expect(backdrop().classList.contains('paused')).toBe(true);

    await rerender({ artId: 'a', mini: false });
    expect(backdrop().classList.contains('paused')).toBe(false);
  });

  it('is pinned to the screen in fullscreen', () => {
    render(NowPlayingBackdrop, { artId: 'a', fullscreen: true });
    expect(backdrop().classList.contains('fullscreen')).toBe(true);
  });

  it('pauses the drift when the window loses focus and resumes on focus', async () => {
    render(NowPlayingBackdrop, { artId: 'a' });
    expect(backdrop().classList.contains('paused')).toBe(false);

    await fireEvent(window, new Event('blur'));
    expect(backdrop().classList.contains('paused')).toBe(true);

    await fireEvent(window, new Event('focus'));
    expect(backdrop().classList.contains('paused')).toBe(false);
  });

  it('decodes the art off the main thread', () => {
    render(NowPlayingBackdrop, { artId: 'a' });
    const img = backdrop().querySelector('img');
    expect(img?.getAttribute('decoding')).toBe('async');
    expect(img?.getAttribute('loading')).toBe('eager');
  });
});
