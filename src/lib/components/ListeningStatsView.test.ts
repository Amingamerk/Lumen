import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { ListeningStats } from '../ipc';
import { LibraryStore } from '../stores/library.svelte';
import { fakeBridge, tracks } from '../testing';
import ListeningStatsView from './ListeningStatsView.svelte';

function sampleStats(range: 'week' | 'month' | 'all', totalPlays = 15): ListeningStats {
  const rows = tracks();
  return {
    range,
    totalPlays,
    totalListenedMs: totalPlays * 180_000,
    uniqueTracks: 3,
    services: [
      { source: 'youtube', plays: 9, listenedMs: 9 * 180_000 },
      { source: 'soundcloud', plays: 4, listenedMs: 4 * 180_000 },
      { source: 'spotify', plays: 2, listenedMs: 2 * 180_000 },
    ],
    topTracks: [
      { track: rows[0], plays: 8, listenedMs: 8 * 180_000 },
      { track: rows[1], plays: 5, listenedMs: 5 * 180_000 },
    ],
    topArtists: [
      { name: 'Ada Brook', plays: 10, listenedMs: 10 * 180_000, coverTrack: rows[0].id },
      { name: 'Nils Lind', plays: 5, listenedMs: 5 * 180_000, coverTrack: null },
    ],
  };
}

describe('ListeningStatsView', () => {
  it('renders summary metrics, per-service breakdown, top tracks, and switches ranges', async () => {
    const bridge = fakeBridge();
    bridge.listeningStatsByRange = {
      week: sampleStats('week', 15),
      month: sampleStats('month', 40),
      all: sampleStats('all', 120),
    };
    const library = new LibraryStore(bridge);
    const onartist = vi.fn();
    render(ListeningStatsView, { props: { library, onartist } });

    expect(await screen.findByText('15')).toBeTruthy();
    expect(screen.getByText('YouTube Music')).toBeTruthy();
    expect(screen.getByText('SoundCloud')).toBeTruthy();
    expect(screen.getByText('Spotify')).toBeTruthy();
    expect(screen.getByText('60%')).toBeTruthy();

    await fireEvent.click(screen.getByRole('radio', { name: 'All time' }));
    expect(await screen.findByText('120')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: `Play ${tracks()[0].title}` }));
    expect(bridge.commands).toContainEqual([
      'playList',
      { kind: 'row', ids: [tracks()[0].id, tracks()[1].id] },
      0,
      tracks()[0].id,
    ]);

    await fireEvent.click(screen.getByRole('button', { name: 'Search for Ada Brook' }));
    expect(onartist).toHaveBeenCalledWith('Ada Brook');
  });

  it('shows empty state when there are no plays and surfaces private session status', async () => {
    const bridge = fakeBridge();
    const library = new LibraryStore(bridge);
    library.privateSession = true;
    render(ListeningStatsView, { props: { library, onartist: () => {} } });

    expect(await screen.findByText('No listening stats yet')).toBeTruthy();
    expect(screen.getByText(/Private session is on/)).toBeTruthy();

    library.privateSession = false;
    await waitFor(() => expect(screen.queryByText(/Private session is on/)).toBeNull());
  });
});
