import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { PlaylistSummary } from '../ipc';
import PlaylistCard from './PlaylistCard.svelte';

function playlist(overrides: Partial<PlaylistSummary> = {}): PlaylistSummary {
  return {
    id: 'p1',
    name: 'Night shift',
    trackCount: 12,
    durationMs: 0,
    withoutLength: 0,
    coverTrack: null,
    importedFrom: null,
    ...overrides,
  };
}

describe('PlaylistCard', () => {
  it('shows the playlist name and track count', () => {
    render(PlaylistCard, { props: { playlist: playlist({ name: 'Focus', trackCount: 3 }), onopen: () => {} } });

    expect(screen.getByText('Focus')).toBeTruthy();
    expect(screen.getByText('3 tracks')).toBeTruthy();
  });

  it('opens the playlist when activated', async () => {
    const onopen = vi.fn();
    render(PlaylistCard, { props: { playlist: playlist({ id: 'mix-1' }), onopen } });

    await fireEvent.click(screen.getByRole('link', { name: /Night shift, playlist/ }));

    expect(onopen).toHaveBeenCalledWith('mix-1');
  });

  it('describes an imported playlist by its source in the accessible name', () => {
    render(PlaylistCard, {
      props: { playlist: playlist({ importedFrom: 'spotify', name: 'Liked' }), onopen: () => {} },
    });

    expect(screen.getByRole('link', { name: 'Liked, playlist from Spotify, 12 tracks' })).toBeTruthy();
  });

  it('does not mention an import source for a local playlist', () => {
    render(PlaylistCard, { props: { playlist: playlist({ importedFrom: null }), onopen: () => {} } });

    expect(screen.getByRole('link', { name: 'Night shift, playlist, 12 tracks' })).toBeTruthy();
  });
});
