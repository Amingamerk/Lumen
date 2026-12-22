import { render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { LoadingStage, PlayerState } from '../../ipc';
import { MiniPlayerStore } from '../../stores/miniPlayer.svelte';
import { appStores, fakeBridge, playerState } from '../../testing';
import MiniPlayer from '../MiniPlayer.svelte';
import NowPlayingCinemaControls from '../NowPlayingCinemaControls.svelte';
import PlayerBar from '../PlayerBar.svelte';

const loading = (loadingStage: LoadingStage, more: Partial<PlayerState> = {}) =>
  playerState({ status: 'loading', loadingStage, ...more });

function open(where: 'bar' | 'mini' | 'cinema', state: PlayerState | null) {
  const bridge = fakeBridge();
  const { player, library } = appStores(bridge);
  player.state = state;
  if (where === 'bar') {
    render(PlayerBar, { player, library, queueOpen: false, ontogglequeue: vi.fn() });
  } else if (where === 'mini') {
    render(MiniPlayer, { player, mini: new MiniPlayerStore(bridge) });
  } else {
    render(NowPlayingCinemaControls, { player, library });
  }
  const ring = () => screen.queryByRole('progressbar', { name: 'Loading song' });
  const filled = () => Number(ring()?.getAttribute('aria-valuenow'));
  return { player, ring, filled };
}

describe.each(['bar', 'mini'] as const)('loading ring in the %s', (where) => {
  it('is absent while nothing plays and while a song plays', () => {
    expect(open(where, null).ring()).toBeNull();
    document.body.replaceChildren();
    expect(open(where, playerState()).ring()).toBeNull();
  });

  it('advances through the stages, fills when the song plays and goes', async () => {
    const { player, ring, filled } = open(where, loading({ stage: 'resolving' }));
    expect(filled()).toBe(55);
    expect(ring()?.dataset.stage).toBe('resolving');

    player.state = loading({ stage: 'waiting', readyAtMs: Date.now() + 5_000 });
    await waitFor(() => expect(filled()).toBe(75));

    player.state = loading({ stage: 'opening' });
    await waitFor(() => expect(filled()).toBe(90));

    player.state = playerState();
    await waitFor(() => expect(filled()).toBe(100));
    expect(ring()?.dataset.stage).toBe('done');
    await waitFor(() => expect(ring()).toBeNull(), { timeout: 2_000 });
  });

  it('goes at once when a loading song is paused', async () => {
    const { player, ring } = open(where, loading({ stage: 'opening' }));

    player.state = playerState({ status: 'paused' });

    await waitFor(() => expect(ring()).toBeNull());
  });

  it('starts over for a lost stream', async () => {
    const { player, filled } = open(where, loading({ stage: 'opening' }));

    player.state = loading({ stage: 'resolving' }, { status: 'reconnecting' });

    await waitFor(() => expect(filled()).toBe(55));
  });
});

describe('loading words in the player bar', () => {
  it('names the stage, and only says that it reconnects', async () => {
    const { player } = open('bar', loading({ stage: 'resolving' }));
    const bar = within(screen.getByRole('region', { name: 'Player' }));
    expect(bar.getByText('Resolving…')).toBeTruthy();

    player.state = loading({ stage: 'waiting', readyAtMs: Date.now() + 5_000 });
    await waitFor(() => expect(bar.getByText('Almost ready…')).toBeTruthy());

    player.state = loading({ stage: 'opening' });
    await waitFor(() => expect(bar.getByText('Buffering…')).toBeTruthy());

    player.state = loading({ stage: 'resolving' }, { status: 'reconnecting' });
    await waitFor(() => expect(bar.getByText('Reconnecting…')).toBeTruthy());
  });
});

describe.each(['bar', 'mini', 'cinema'] as const)('the countdown in the %s', (where) => {
  afterEach(() => vi.useRealTimers());

  const NOW = 1_700_000_000_000;
  const left = () => screen.queryByText(/^\d+ s$/);
  const shown = () => left()?.textContent?.trim();
  const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms);
  const waiting = () => loading({ stage: 'waiting', readyAtMs: NOW + 4_500 });

  it('counts down the seconds of the wait, outside anything announced', async () => {
    vi.useFakeTimers({ now: NOW });
    open(where, waiting());
    await pass(0);

    expect(shown()).toBe('5 s');
    expect(left()?.closest('[role="status"], [aria-live]')).toBeNull();
    await pass(500);
    expect(shown()).toBe('4 s');
    await pass(3_000);
    expect(shown()).toBe('1 s');
    await pass(1_000);
    expect(left()).toBeNull();
  });

  it('goes when the wait is over before its time', async () => {
    vi.useFakeTimers({ now: NOW });
    const { player } = open(where, waiting());
    await pass(0);

    for (const next of [loading({ stage: 'opening' }), playerState()]) {
      player.state = next;
      await pass(0);
      expect(left()).toBeNull();
      player.state = waiting();
      await pass(0);
      expect(shown()).toBe('5 s');
    }
  });
});
