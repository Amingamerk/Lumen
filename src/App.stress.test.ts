import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import type { Route } from './lib/ipc';
import { appStores, fakeBridge, idleState, playerState, tracks, trackSlice } from './lib/testing';

function setupAppBridge() {
  const bridge = fakeBridge();
  bridge.lists = Array.from({ length: 20 }, (_, i) => ({
    id: `pl-${i + 1}`,
    name: `Playlist ${i + 1}`,
    entries: trackSlice(0, 3, 3).tracks,
  }));
  bridge.pages = {
    'hit-1': {
      hit: {
        id: 'hit-1',
        kind: 'album',
        title: 'Stress Album',
        by: ['Artist'],
        detail: '2026',
        hasArt: false,
        openable: true,
      },
      status: 'ready',
      tracks: tracks(),
    },
  };
  return bridge;
}

describe('App stress', () => {
  it('cycles all 6 routes, 20 playlists, mini-player, NowPlayingView and cleans up all listeners', async () => {
    const bridge = setupAppBridge();
    const playing = playerState({
      status: 'playing',
      current: { key: 1, track: tracks()[0], autoplay: false, alone: false },
    });
    bridge.snapshotState = playing;

    const view = render(App, { props: appStores(bridge) });
    await waitFor(() => expect(bridge.allListeners).toBeGreaterThan(0));

    // Open NowPlayingView via the PlayerBar cover button.
    const openNowPlaying = await screen.findByRole('button', { name: 'Open now playing view' });
    await fireEvent.click(openNowPlaying);
    expect(await screen.findByRole('dialog', { name: 'Now playing view' })).toBeTruthy();

    // When player.state.current becomes null, NowPlayingView must auto-close.
    bridge.emitPlayer({ ...idleState(), revision: playing.revision + 1 });
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Now playing view' })).toBeNull();
    });

    // Rapidly cycle through all 6 routes + 20 playlist switches while firing events.
    const routes: Route[] = [
      { view: 'home' },
      { view: 'search' },
      { view: 'library' },
      { view: 'settings' },
      { view: 'hit', id: 'hit-1' },
      ...bridge.lists.map((list): Route => ({ view: 'playlist', id: list.id })),
    ];

    let rev = playing.revision + 2;
    for (let i = 0; i < routes.length; i += 1) {
      await bridge.navigate(routes[i]);
      bridge.emitPlayer(playerState({ revision: rev++, status: i % 2 === 0 ? 'playing' : 'paused' }));
      bridge.emitLikes({
        revision: i + 1,
        trackId: `t-${i}`,
        liked: i % 2 === 0,
        likedCount: i + 1,
      });
      if (i % 5 === 0) {
        bridge.emitMiniPlayer(true);
        bridge.emitMiniPlayer(false);
      }
    }

    view.unmount();
    await waitFor(() => expect(bridge.allListeners).toBe(0));
  }, 15_000);

  it('cleans up every listener when getAvailableUpdate or getAppState rejects during connect()', async () => {
    const bridge = fakeBridge();
    bridge.failSnapshot = new Error('snapshot failed');
    bridge.getAvailableUpdate = async () => {
      bridge.calls.push('getAvailableUpdate');
      throw new Error('release check failed');
    };

    const view = render(App, { props: appStores(bridge) });
    await waitFor(() => expect(bridge.calls).toContain('getAvailableUpdate'));
    await waitFor(() => expect(bridge.calls).toContain('getAppState'));

    view.unmount();
    await waitFor(() => expect(bridge.allListeners).toBe(0));
  });

  it('does not call getHome in the background when Home is not the active route', async () => {
    const bridge = fakeBridge();
    const view = render(App, { props: appStores(bridge) });

    // Wait for initial Home load.
    await waitFor(() => expect(bridge.homeSources.length).toBeGreaterThanOrEqual(1));

    // Navigate away from Home to Settings.
    await bridge.navigate({ view: 'settings' });
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Settings' })).toBeTruthy());

    const homeCallsBefore = bridge.homeSources.length;

    // Emit library, history, and playlist mutations while off Home.
    bridge.emitLikes({ revision: 10, trackId: 't-1', liked: true, likedCount: 1 });
    bridge.emitHistory({ revision: 11, playedCount: 5 });
    bridge.emitPlaylists({ revision: 12, playlists: [], changed: 'night-shift' });
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(bridge.homeSources.length).toBe(homeCallsBefore);

    view.unmount();
    await waitFor(() => expect(bridge.allListeners).toBe(0));
  });
});
