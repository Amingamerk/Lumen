import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { TrackRow } from '../ipc';
import { spotifyOnly } from '../sources';
import { tracks } from '../testing';
import WithSwitch from '../testing/WithSwitch.svelte';
import TrackList from './TrackList.svelte';

describe('TrackList', () => {
  it('asks for a picture only for the rows that have one, by track id', () => {
    const rows = tracks().slice(0, 2);
    const { container } = render(TrackList, {
      tracks: rows,
      labelledby: 'heading',
      onplay: () => {},
    });

    const pictures = [...container.querySelectorAll('img')].map((img) => img.getAttribute('src'));
    expect(rows.map((row) => row.hasArt)).toEqual([true, false]);
    expect(pictures).toEqual([`http://lumen.localhost/art/64/${rows[0].id}`]);
  });

  it('shows no length for a song whose length is not known yet', () => {
    const [known, unknown] = tracks().slice(0, 2).map((row, at) => ({
      ...row,
      durationMs: at === 0 ? 201_000 : 0,
    }));
    const { container } = render(TrackList, {
      tracks: [known, unknown],
      labelledby: 'heading',
      onplay: () => {},
    });

    const lines = [...container.querySelectorAll('.track-meta')].map((p) => p.textContent?.trim() ?? '');
    expect(lines[0].endsWith(' · 3:21')).toBe(true);
    expect(lines[1]).not.toMatch(/\d:\d\d$/);
    expect(lines[1]).not.toMatch(/ · $/);
  });

  it('queues a song next or last from its own buttons, and keeps the play label', async () => {
    const [row] = tracks();
    const onqueue = vi.fn();
    const onplay = vi.fn();
    render(TrackList, { tracks: [row], labelledby: 'heading', onplay, onqueue });

    await fireEvent.click(screen.getByRole('button', { name: `Queue ${row.title} to play next` }));
    await fireEvent.click(screen.getByRole('button', { name: `Add ${row.title} to the queue` }));

    expect(onqueue.mock.calls).toEqual([
      [row.id, 'next', row.title],
      [row.id, 'last', row.title],
    ]);
    expect(onplay).not.toHaveBeenCalled();
    expect(
      screen.getByRole('button', { name: `Play ${row.title} by ${row.artists.join(', ')}` }),
    ).toBeTruthy();
  });

  it('has no radio button where nothing can start one', () => {
    render(TrackList, { tracks: tracks().slice(0, 1), labelledby: 'heading', onplay: () => {} });

    expect(screen.queryByRole('button', { name: /^Start radio/ })).toBeNull();
  });

  it('has no queue buttons without a handler', () => {
    render(TrackList, { tracks: tracks().slice(0, 1), labelledby: 'heading', onplay: () => {} });

    expect(screen.queryByRole('button', { name: /to the queue$/ })).toBeNull();
  });

  it('marks the badge of a service that will not play, and counts it for nothing', () => {
    const [row] = tracks();
    const merged: TrackRow = {
      ...row,
      sources: [
        { source: 'soundcloud', badge: 'SC', unplayable: true },
        { source: 'spotify', badge: 'SP' },
      ],
    };
    const { container } = render(TrackList, {
      tracks: [merged],
      labelledby: 'heading',
      onplay: () => {},
    });

    const barred = [...container.querySelectorAll('.badge[data-barred]')];
    expect(barred.map((badge) => badge.getAttribute('data-source'))).toEqual(['soundcloud']);
    expect(spotifyOnly(merged)).toBe(true);
  });

  it('greys out a song with no match while the Spotify account cannot play it', () => {
    const [row] = tracks();
    const { container } = render(TrackList, {
      tracks: [{ ...row, unmatched: true }],
      labelledby: 'heading',
      onplay: () => {},
      onqueue: () => {},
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
      props: { off, component: TrackList, props: { tracks: [{ ...row, unmatched: true }], labelledby: 'heading', onplay: () => {} } },
    });

    const song = container.querySelector('[data-unmatched]');
    expect(song?.textContent).toContain(label);
    expect(song?.querySelector('[title^="Turn it on in Settings"]') !== null).toBe(off);
  });
});
