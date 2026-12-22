import { describe, expect, it, vi } from 'vitest';
import { deferred, fakeBridge, searchView, tracks } from '../testing';
import { CatalogStore } from './catalog.svelte';

function setUp() {
  const bridge = fakeBridge();
  return { bridge, catalog: new CatalogStore(bridge) };
}

describe('CatalogStore', () => {
  it('knows nothing before it asks Rust', () => {
    const { bridge, catalog } = setUp();

    expect([catalog.home, catalog.search]).toEqual([null, null]);
    expect(bridge.calls).toEqual([]);
  });

  it('mirrors the Home shelves, asking once', async () => {
    const { bridge, catalog } = setUp();
    bridge.played = tracks();

    await catalog.loadHome();

    expect(catalog.home?.recent.map((row) => row.id)).toEqual(tracks().map((row) => row.id));
    expect(catalog.home?.liked).toEqual([]);
    expect(catalog.home?.playlists.map((list) => list.name)).toEqual(['Night shift']);
    expect(bridge.calls).toEqual(['getHome']);
  });

  it('has no cards on Home for an empty library', async () => {
    const { bridge, catalog } = setUp();
    bridge.lists = [];

    await catalog.loadHome();

    expect(catalog.home).toEqual({
      source: null,
      quick: [],
      recent: [],
      liked: [],
      playlists: [],
    });
  });

  it('asks again for the shelves of the chosen source, also after a library event', async () => {
    const { bridge, catalog } = setUp();
    await catalog.connect();
    await catalog.loadHome();
    const leave = catalog.watchHome();

    await catalog.setHomeSource('spotify');
    await bridge.likeTrack('t1');

    await vi.waitFor(() => expect(bridge.homeSources).toEqual([null, 'spotify', 'spotify']));
    expect(catalog.homeSource).toBe('spotify');
    leave();
  });

  describe('Home asked for ahead of its page', () => {
    it('is not asked for again when the page opens before the answer', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();

      catalog.prefetchHome();
      const leave = catalog.watchHome();

      await vi.waitFor(() => expect(catalog.home).not.toBeNull());
      catalog.prefetchHome();
      expect(bridge.calls.filter((call) => call === 'getHome')).toHaveLength(1);
      leave();
    });

    it('is asked for again when the library changed while the answer was on its way', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();
      catalog.prefetchHome();

      await bridge.likeTrack('t1');
      const leave = catalog.watchHome();

      await vi.waitFor(() => expect(catalog.home?.liked.map((row) => row.id)).toEqual(['t1']));
      expect(bridge.calls.filter((call) => call === 'getHome')).toHaveLength(2);
      leave();
    });

    it('is asked for by the page when the early ask failed', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();
      const getHome = bridge.getHome.bind(bridge);
      bridge.getHome = async () => {
        throw 'busy';
      };
      catalog.prefetchHome();
      await vi.waitFor(() => expect(catalog.error).toBe('busy'));
      bridge.getHome = getHome;

      const leave = catalog.watchHome();

      await vi.waitFor(() => expect(catalog.home).not.toBeNull());
      leave();
    });
  });

  describe('Home after a library event', () => {
    it('shows a new like after one event while Home is active', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();
      await catalog.loadHome();
      const leave = catalog.watchHome();

      await bridge.likeTrack('t1');

      await vi.waitFor(() => expect(catalog.home?.liked.map((row) => row.id)).toEqual(['t1']));
      expect(bridge.calls.filter((call) => call === 'getHome')).toHaveLength(2);
      leave();
    });

    it('shows a new play after one event while Home is active', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();
      await catalog.loadHome();
      const leave = catalog.watchHome();

      bridge.played = [tracks()[1]];
      bridge.emitHistory({ revision: 1, playedCount: 1 });

      await vi.waitFor(() => expect(catalog.home?.recent.map((row) => row.id)).toEqual(['t2']));
      leave();
    });

    it('shows a new playlist after one event while Home is active', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();
      await catalog.loadHome();
      const leave = catalog.watchHome();

      await bridge.createPlaylist('Mix');

      await vi.waitFor(() =>
        expect(catalog.home?.playlists.map((list) => list.name)).toEqual(['Night shift', 'Mix']),
      );
      leave();
    });

    it('does not fetch Home in the background while unmounted, and refreshes on next visit', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();
      await catalog.loadHome();
      const leave = catalog.watchHome();
      leave();

      await bridge.likeTrack('t1');
      await new Promise((resolve) => setTimeout(resolve, 10));
      expect(bridge.calls.filter((call) => call === 'getHome')).toHaveLength(1);

      const leaveAgain = catalog.watchHome();
      await vi.waitFor(() => expect(catalog.home?.liked.map((row) => row.id)).toEqual(['t1']));
      expect(bridge.calls.filter((call) => call === 'getHome')).toHaveLength(2);
      leaveAgain();
    });

    it('does not ask for Home before Home was opened', async () => {
      const { bridge, catalog } = setUp();
      await catalog.connect();

      await bridge.likeTrack('t1');

      expect(bridge.calls).not.toContain('getHome');
    });
  });

  describe('Home rows', () => {
    const found = { because: null, more: tracks(), rediscover: [] };
    const none = { because: null, more: [], rediscover: [] };

    it('stay while a new visit asks for them', async () => {
      const { bridge, catalog } = setUp();
      bridge.homeRecs = found;
      await catalog.loadRecs();
      expect(catalog.recs).toEqual(found);

      const next = catalog.loadRecs();

      expect(catalog.recs).toEqual(found);
      await next;
      expect(bridge.calls).toEqual(['getHomeRecs', 'getHomeRecs']);
    });

    it('are empty when they cannot be had', async () => {
      const { bridge, catalog } = setUp();
      bridge.failCatalog = 'library unavailable';

      await catalog.loadRecs();

      expect(catalog.recs).toEqual(none);
      expect(catalog.error).toContain('library unavailable');
    });
  });

  it('keeps the Home rows of the last visit when the new ones cannot be had', async () => {
    const { bridge, catalog } = setUp();
    bridge.homeRecs = { because: null, more: tracks(), rediscover: [] };
    await catalog.loadRecs();
    bridge.failCatalog = 'library unavailable';

    await catalog.loadRecs();

    expect(catalog.recs?.more).toEqual(tracks());
    expect(catalog.error).toContain('library unavailable');
  });

  describe('Discover', () => {
    it('keeps the last page until the new answer arrives, and when it fails', async () => {
      const { bridge, catalog } = setUp();
      bridge.discover.forYou = tracks();
      await catalog.openDiscover();
      const last = catalog.discover;

      const next = catalog.openDiscover();
      expect(catalog.discover).toBe(last);
      await next;

      bridge.failCatalog = 'library unavailable';
      await catalog.openDiscover();
      expect(catalog.discover?.forYou).toEqual(tracks());
      expect(catalog.error).toContain('library unavailable');
    });

    it('goes back to the chip of the page on show when another chip cannot be had', async () => {
      const { bridge, catalog } = setUp();
      await catalog.openDiscover();
      bridge.failCatalog = 'library unavailable';

      await catalog.setDiscoverSource('soundcloud');

      expect(catalog.discoverSource).toBe('all');
      expect(catalog.discover?.source).toBeNull();
    });

    it('leaves the newer chip selected when an older chip fails late', async () => {
      const { bridge, catalog } = setUp();
      await catalog.openDiscover();
      const slow = deferred<undefined>();
      vi.spyOn(bridge, 'getDiscover').mockImplementationOnce(async () => {
        await slow.promise;
        throw 'library unavailable';
      });

      const older = catalog.setDiscoverSource('youtube');
      await catalog.setDiscoverSource('soundcloud');
      slow.resolve(undefined);
      await older;

      expect(catalog.discoverSource).toBe('soundcloud');
      expect(catalog.discover?.source).toBe('soundcloud');
    });

    it('does not let a late answer replace a newer one', async () => {
      const { bridge, catalog } = setUp();
      const ask = bridge.getDiscover;
      const slow = deferred<undefined>();
      vi.spyOn(bridge, 'getDiscover').mockImplementationOnce(async (source) => {
        await slow.promise;
        return ask(source);
      });

      const first = catalog.openDiscover();
      await catalog.setDiscoverSource('soundcloud');
      slow.resolve(undefined);
      await first;

      expect(catalog.discover?.source).toBe('soundcloud');
    });
  });

  it('opens the search Rust remembers', async () => {
    const { bridge, catalog } = setUp();
    bridge.remembered = { query: 'ferry', filter: 'soundcloud', kind: 'all' };

    await catalog.openSearch();

    expect(catalog.search).toEqual(searchView('ferry', 'soundcloud'));
  });

  it('submits to Rust and mirrors the event that answers', async () => {
    const { bridge, catalog } = setUp();
    await catalog.connect();

    await catalog.submitSearch('no such words', 'youtube');

    expect(bridge.searches).toEqual([{ query: 'no such words', filter: 'youtube' }]);
    expect(catalog.search).toEqual(searchView('no such words', 'youtube', { revision: 1 }));
  });

  it('tells Rust which chip was chosen without submitting', async () => {
    const { bridge, catalog } = setUp();
    await catalog.connect();

    await catalog.setSearchFilter('soundcloud');

    expect(bridge.filterChanges).toEqual(['soundcloud']);
    expect(bridge.searches).toEqual([]);
    expect(catalog.search?.filter).toBe('soundcloud');
  });

  it('drops a view older than the one it has', async () => {
    const { bridge, catalog } = setUp();
    await catalog.connect();

    bridge.emitSearch(searchView('new', 'all', { revision: 5 }));
    bridge.emitSearch(searchView('old', 'all', { revision: 4 }));

    expect(catalog.search?.query).toBe('new');
  });

  it('does not let the remembered search overwrite a newer event', async () => {
    const { bridge, catalog } = setUp();
    await catalog.connect();
    const slow = deferred<undefined>();
    bridge.beforeRemembered = () => slow.promise;

    const opening = catalog.openSearch();
    await catalog.submitSearch('ferry', 'all');
    slow.resolve(undefined);
    await opening;

    expect(catalog.search?.query).toBe('ferry');
  });

  it('stops listening for search changes', async () => {
    const { bridge, catalog } = setUp();
    const disconnect = await catalog.connect();
    expect(bridge.searchListeners).toBe(1);

    disconnect();

    expect(bridge.searchListeners).toBe(0);
  });

  it('says why a search command failed', async () => {
    const { bridge, catalog } = setUp();
    bridge.failCatalog = 'search unavailable';

    await catalog.submitSearch('ferry', 'all');

    expect(catalog.error).toBe('search unavailable');
  });

  it('keeps what it has and says why when Rust fails, then recovers', async () => {
    const { bridge, catalog } = setUp();
    await catalog.loadHome();
    bridge.failCatalog = 'catalog unavailable';

    await catalog.loadHome();

    expect(catalog.error).toBe('catalog unavailable');
    expect(catalog.home).not.toBeNull();

    bridge.failCatalog = null;
    await catalog.loadHome();

    expect(catalog.error).toBeNull();
  });
});
