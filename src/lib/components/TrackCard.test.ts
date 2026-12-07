import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { tracks } from '../testing';
import WithSwitch from '../testing/WithSwitch.svelte';
import TrackCard from './TrackCard.svelte';

describe('TrackCard', () => {
  it('plays a song that can play', async () => {
    const onplay = vi.fn();
    const [track] = tracks();
    render(TrackCard, { track, onplay });

    await fireEvent.click(screen.getByRole('button', { name: /^Play / }));

    expect(onplay).toHaveBeenCalledTimes(1);
  });

  it('greys out a song that cannot play, says why and does nothing on a click', async () => {
    const onplay = vi.fn();
    const [track] = tracks();
    const { container } = render(TrackCard, { track: { ...track, unplayable: 'blocked' }, onplay });

    expect(screen.queryByRole('button')).toBeNull();
    const card = container.querySelector('[data-unplayable="blocked"]') as HTMLElement;
    expect(card).not.toBeNull();
    expect(card.textContent).toContain('Not available here');

    await fireEvent.click(card);

    expect(onplay).not.toHaveBeenCalled();
  });

  it('greys out a song with no match while the Spotify account cannot play it', () => {
    const [track] = tracks();
    const { container } = render(TrackCard, {
      track: { ...track, unmatched: true },
      onplay: () => {},
    });

    expect(screen.queryByRole('button')).toBeNull();
    expect(container.querySelector('[data-unmatched]')?.textContent).toContain('Not matched yet');
  });

  it.each([
    [true, 'Spotify playback is off'],
    [false, 'Not matched yet'],
  ])('says why a song with no match is greyed out, switched off: %s', (off, label) => {
    const [row] = tracks();
    const { container } = render(WithSwitch, {
      props: { off, component: TrackCard, props: { track: { ...row, unmatched: true }, onplay: () => {} } },
    });

    const song = container.querySelector('[data-unmatched]');
    expect(song?.textContent).toContain(label);
    expect(song?.querySelector('[title^="Turn it on in Settings"]') !== null).toBe(off);
  });
});
