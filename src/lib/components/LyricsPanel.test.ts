import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { TrackLyrics } from '../ipc';
import { appStores, deferred, fakeBridge, playerState } from '../testing';
import LyricsPanel, { type LyricsState } from './LyricsPanel.svelte';

function makePlayer(positionMs = 0) {
  const bridge = fakeBridge();
  bridge.snapshotState = { ...playerState(), positionMs };
  const { player } = appStores(bridge);
  player.state = bridge.snapshotState;
  player.positionMs = positionMs;
  return { bridge, player };
}

const SYNCED: TrackLyrics = {
  trackId: 't1',
  status: 'synced',
  synced: [
    { timeMs: 0, text: 'First line' },
    { timeMs: 5000, text: 'Second line' },
    { timeMs: 12_000, text: 'Third line' },
  ],
  plain: null,
  source: 'lrclib',
};

describe('LyricsPanel', () => {
  it('shows empty state when no trackId is provided', () => {
    const { player } = makePlayer();
    render(LyricsPanel, { props: { player, trackId: null } });

    expect(screen.getByText('Nothing playing')).toBeTruthy();
  });

  it('shows loading state while fetching lyrics and renders synced lyrics on resolve', async () => {
    const { player } = makePlayer(6000);
    const pending = deferred<TrackLyrics>();
    vi.spyOn(player, 'getLyrics').mockReturnValue(pending.promise);

    render(LyricsPanel, { props: { player, trackId: 't1' } });
    expect(screen.getByRole('status', { name: 'Loading lyrics…' })).toBeTruthy();

    pending.resolve(SYNCED);
    await waitFor(() => {
      expect(screen.getByRole('list', { name: 'Synced lyrics' })).toBeTruthy();
    });

    const activeLine = screen.getByRole('button', { name: 'Second line' });
    expect(activeLine.getAttribute('aria-current')).toBe('true');
    expect(screen.getByRole('button', { name: 'First line' }).hasAttribute('data-past')).toBe(true);
    expect(screen.getByText('Lyrics via lrclib')).toBeTruthy();
  });

  it('seeks when a synced lyric line is clicked', async () => {
    const { player } = makePlayer(0);
    vi.spyOn(player, 'getLyrics').mockResolvedValue(SYNCED);
    const seek = vi.spyOn(player, 'seek').mockResolvedValue(true);

    render(LyricsPanel, { props: { player, trackId: 't1' } });
    const third = await screen.findByRole('button', { name: 'Third line' });
    await fireEvent.click(third);

    expect(seek).toHaveBeenCalledWith(12_000);
  });

  it('renders plain lyrics with source credit', async () => {
    const { player } = makePlayer();
    vi.spyOn(player, 'getLyrics').mockResolvedValue({
      trackId: 't1',
      status: 'plain',
      synced: [],
      plain: 'Line one\nLine two',
      source: 'lrclib',
    });

    render(LyricsPanel, { props: { player, trackId: 't1' } });
    expect(await screen.findByText('Unsynced lyrics')).toBeTruthy();
    expect(screen.getByText(/Line one/)).toBeTruthy();
    expect(screen.getByText('Lyrics via lrclib')).toBeTruthy();
  });

  it('renders instrumental and not-found states', async () => {
    const { player } = makePlayer();
    const getLyrics = vi.spyOn(player, 'getLyrics').mockResolvedValue({
      trackId: 't1',
      status: 'instrumental',
      synced: [],
      plain: null,
      source: null,
    });

    const first = render(LyricsPanel, { props: { player, trackId: 't1' } });
    expect(await screen.findByText('Instrumental track')).toBeTruthy();
    first.unmount();

    getLyrics.mockResolvedValue({
      trackId: 't2',
      status: 'notFound',
      synced: [],
      plain: null,
      source: null,
    });
    render(LyricsPanel, { props: { player, trackId: 't2' } });
    expect(await screen.findByText('No lyrics found')).toBeTruthy();
  });

  it('shows error state and retries self-fetched lyrics', async () => {
    const { player } = makePlayer();
    const getLyrics = vi
      .spyOn(player, 'getLyrics')
      .mockRejectedValueOnce(new Error('network down'))
      .mockResolvedValueOnce(SYNCED);

    render(LyricsPanel, { props: { player, trackId: 't1' } });
    expect(await screen.findByRole('alert')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(getLyrics).toHaveBeenCalledTimes(2);
      expect(screen.getByRole('list', { name: 'Synced lyrics' })).toBeTruthy();
    });
  });

  it('uses preloaded state without calling player.getLyrics and delegates retry', async () => {
    const { player } = makePlayer();
    const getLyrics = vi.spyOn(player, 'getLyrics');
    const retry = vi.fn();
    const preloaded: LyricsState = {
      loading: false,
      error: 'failed to load',
      lyrics: null,
      retry,
    };

    render(LyricsPanel, { props: { player, trackId: 't1', preloaded } });
    expect(getLyrics).not.toHaveBeenCalled();
    expect(screen.getByRole('alert').textContent).toBe('failed to load');

    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(retry).toHaveBeenCalledTimes(1);
  });

  it('pauses auto-follow on wheel scroll and resumes on Jump to current line', async () => {
    const { player } = makePlayer(5500);
    vi.spyOn(player, 'getLyrics').mockResolvedValue(SYNCED);

    const { container } = render(LyricsPanel, { props: { player, trackId: 't1' } });
    await screen.findByRole('list', { name: 'Synced lyrics' });

    const panel = container.querySelector('.lyrics-panel');
    if (!panel) throw new Error('expected .lyrics-panel');
    await fireEvent.wheel(panel);

    const jump = await screen.findByRole('button', { name: 'Jump to current line' });
    await fireEvent.click(jump);
    expect(screen.queryByRole('button', { name: 'Jump to current line' })).toBeNull();
  });
});
