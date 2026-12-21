import { render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from './App.svelte';
import { appStores, fakeBridge } from './lib/testing';
import { deferred } from './lib/testing/deferred';

const loaded = vi.hoisted(() => new Set<string>());
const PAGES = ['discover', 'library', 'nowPlaying', 'playlist', 'search'];

vi.mock('./routes/Discover.svelte', (original) => (loaded.add('discover'), original()));
vi.mock('./routes/Library.svelte', (original) => (loaded.add('library'), original()));
vi.mock('./routes/Playlist.svelte', (original) => (loaded.add('playlist'), original()));
vi.mock('./routes/Search.svelte', (original) => (loaded.add('search'), original()));
vi.mock('./lib/components/NowPlayingView.svelte', (original) => (
  loaded.add('nowPlaying'), original()
));

const pause = () => new Promise((resolve) => setTimeout(resolve, 600));
const count = (calls: string[], name: string) => calls.filter((call) => call === name).length;

// In order: a module stays loaded for the whole file.
describe('start', () => {
  it('asks for Home before the route is known, and only once', async () => {
    const bridge = fakeBridge();
    const state = deferred<null>();
    const getAppState = bridge.getAppState.bind(bridge);
    bridge.getAppState = () => state.promise.then(getAppState);
    const getHome = bridge.getHome.bind(bridge);
    const home = deferred<null>();
    bridge.getHome = (source) => {
      const answer = getHome(source);
      return home.promise.then(() => answer);
    };

    const view = render(App, { props: appStores(bridge) });
    await waitFor(() => expect(count(bridge.calls, 'getHome')).toBe(1));

    state.resolve(null);
    await waitFor(() => expect(count(bridge.calls, 'getHomeRecs')).toBe(1));
    expect(count(bridge.calls, 'getHome')).toBe(1);

    // The first screen is not there yet, so nothing is loaded in the background.
    await pause();
    expect([...loaded]).toEqual([]);
    view.unmount();
  });

  it('loads no page in the background for the mini player', async () => {
    const bridge = fakeBridge();
    bridge.getMiniPlayer = async () => true;

    const view = render(App, { props: appStores(bridge) });
    await pause();

    expect([...loaded]).toEqual([]);
    view.unmount();
  });

  it('loads the split pages once the first screen is idle, without opening them', async () => {
    const bridge = fakeBridge();

    const view = render(App, { props: appStores(bridge) });
    await screen.findByRole('region', { name: 'Your playlists' });
    await waitFor(() => expect([...loaded].sort()).toEqual(PAGES), { timeout: 4000 });

    expect(bridge.calls).not.toContain('getDiscover');
    expect(screen.queryByRole('heading', { name: 'Library' })).toBeNull();
    view.unmount();
  });
});
