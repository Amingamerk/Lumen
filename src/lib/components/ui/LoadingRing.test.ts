import { render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { LoadingStage, PlayerState } from '../../ipc';
import { MiniPlayerStore } from '../../stores/miniPlayer.svelte';
import { appStores, fakeBridge, playerState } from '../../testing';
import MiniPlayer from '../MiniPlayer.svelte';
import PlayerBar from '../PlayerBar.svelte';

const loading = (loadingStage: LoadingStage, more: Partial<PlayerState> = {}) =>
  playerState({ status: 'loading', loadingStage, ...more });

function open(where: 'bar' | 'mini', state: PlayerState | null) {
  const bridge = fakeBridge();
  const { player, library } = appStores(bridge);
  player.state = state;
  if (where === 'bar') {
    render(PlayerBar, { player, library, queueOpen: false, ontogglequeue: vi.fn() });
  } else {
    render(MiniPlayer, { player, mini: new MiniPlayerStore(bridge) });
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
