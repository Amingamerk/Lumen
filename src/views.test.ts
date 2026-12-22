// The catalog views, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from './lib/testing/app';
import type { SearchStatus, SourceFilter } from './lib/ipc';
import { SOURCE_NAMES } from './lib/sources';
import {
  appStores,
  fakeBridge,
  searchView,
  serviceStatus,
  titled,
  tracks,
  showSearch,
} from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const mainText = () => screen.getByRole('main').textContent;
const pageTitle = () => main().getByRole('heading', { level: 1 }).textContent?.trim();
const section = (name: string) => within(main().getByRole('region', { name }));

async function openApp(bridge = fakeBridge()) {
  const view = render(App, {
    props: appStores(bridge),
  });
  await screen.findByRole('link', { name: /^Night shift, playlist/ });
  return { ...view, bridge };
}

async function go(name: 'Home' | 'Search' | 'Library' | 'Settings') {
  // Search and Settings are in the top bar; the rest are in the sidebar.
  if (name === 'Search') await showSearch();
  else {
    await fireEvent.click(
      name === 'Settings'
        ? screen.getByRole('button', { name })
        : sidebar().getByRole('link', { name }),
    );
  }
  await waitFor(() => expect(pageTitle()).toMatch(titled(name)));
}

describe('Home', () => {
  const shelf = (name: string) => screen.findByRole('region', { name });

  /** A listener who has played two songs, liked one and made a playlist. */
  function listener() {
    const bridge = fakeBridge();
    const [first, second] = tracks();
    bridge.played = [second, first];
    bridge.likedIds = [first.id];
    bridge.rowsById.set(first.id, first);
    return bridge;
  }

  const names = (name: string) =>
    section(name)
      .getAllByRole('button', { name: /^Play (?!all)/ })
      .map((button) => button.getAttribute('aria-label'));
  const source = (name: string) =>
    within(main().getByRole('group', { name: 'Source' })).getByRole<HTMLInputElement>('radio', {
      name,
    });

  it('greets by the time of day instead of naming the page', async () => {
    await openApp(listener());

    expect(pageTitle()).toMatch(/^Good (morning|afternoon|evening)$/);
    expect(main().queryByRole('heading', { name: 'Home' })).toBeNull();
  });

  it('offers a chip for All and each source, with All chosen first', async () => {
    await openApp(listener());
    await shelf('Listen again');

    expect(
      within(main().getByRole('group', { name: 'Source' }))
        .getAllByRole<HTMLInputElement>('radio')
        .map((radio) => [radio.labels?.[0]?.textContent?.trim(), radio.checked]),
    ).toEqual([
      ['All', true],
      ['YouTube\u00a0Music', false],
      ['SoundCloud', false],
      ['Spotify', false],
    ]);
  });

  it('asks Rust for the shelves of the chosen source and says when it has none', async () => {
    const bridge = listener();
    await openApp(bridge);
    await shelf('Listen again');

    await fireEvent.click(source('SoundCloud'));

    expect(await screen.findByText('Nothing from SoundCloud here yet.')).toBeTruthy();
    expect(bridge.homeSources.at(-1)).toBe('soundcloud');
    expect(main().queryByRole('region', { name: 'Listen again' })).toBeNull();
    expect(source('SoundCloud').checked).toBe(true);

    await fireEvent.click(source('All'));

    await shelf('Listen again');
    expect(bridge.homeSources.at(-1)).toBeNull();
  });

  it('filters the recommendation rows by the chip too', async () => {
    const bridge = listener();
    const [first, second] = tracks();
    const cloud = {
      ...second,
      id: 'sc',
      title: 'Cloud Song',
      sources: [{ source: 'soundcloud' as const, badge: 'SC' as const }],
    };
    bridge.homeRecs = { because: null, more: [], rediscover: [first, cloud] };
    await openApp(bridge);
    await shelf('Rediscover');

    await fireEvent.click(source('SoundCloud'));

    await waitFor(() => expect(names('Rediscover')).toEqual(['Play Cloud Song, Juno Park']));
    // The shelf is queued as it is shown.
    await fireEvent.click(section('Rediscover').getByRole('button', { name: /cloud song/i }));
    expect(bridge.commands).toContainEqual(['playList', { kind: 'row', ids: ['sc'] }, 0, 'sc']);
  });

  it('has a grid of quick picks: playlists played lately, then songs', async () => {
    const bridge = listener();
    bridge.playedLists = ['night-shift'];
    await openApp(bridge);

    const picks = within(await screen.findByRole('list', { name: 'Quick picks' }));

    expect(picks.getAllByRole('listitem')).toHaveLength(3);
    await fireEvent.click(picks.getByRole('button', { name: 'Play Harbor Lights, Mira Sol, Juno Park' }));
    expect(bridge.commands).toContainEqual(['playList', { kind: 'recent' }, 1, 't1']);
    await fireEvent.click(picks.getByRole('link', { name: 'Open playlist Night shift' }));
    await waitFor(() => expect(pageTitle()).toBe('Night shift'));
  });

  it('shows liked songs as a song grid that can be played whole', async () => {
    const bridge = listener();
    await openApp(bridge);
    const liked = within(await shelf('Liked songs'));

    expect(liked.getByRole('list').getAttribute('data-layout')).toBe('songs');
    await fireEvent.click(liked.getByRole('button', { name: /^Play all/ }));

    expect(bridge.commands).toContainEqual(['playList', { kind: 'liked' }, 0, 't1']);
  });

  it('shows the recent songs, likes and playlists of the library', async () => {
    await openApp(listener());

    await shelf('Listen again');
    expect(names('Listen again')).toEqual([
      'Play Lamplighter, Juno Park',
      'Play Harbor Lights, Mira Sol, Juno Park',
    ]);
    expect(names('Liked songs')).toHaveLength(1);
    expect(section('Your playlists').getAllByRole('link')).toHaveLength(1);
  });

  it('puts a lazy local cover on a card', async () => {
    await openApp(listener());

    const press = within(await shelf('Listen again')).getByRole('button', { name: /harbor/i });
    const card = press.closest('.card') as HTMLElement;

    expect(card.querySelector('img')?.getAttribute('loading')).toBe('lazy');
    expect(card.querySelector('img')?.getAttribute('src')).toContain('art/300/t1');
  });

  it('plays a song card through the queue in the shelf order', async () => {
    const bridge = listener();
    await openApp(bridge);

    await fireEvent.click(
      within(await shelf('Listen again')).getByRole('button', { name: /harbor/i }),
    );

    expect(bridge.commands).toContainEqual(['playList', { kind: 'recent' }, 1, 't1']);
  });

  it('asks Rust to open a playlist card and shows the playlist it reports', async () => {
    const bridge = listener();
    await openApp(bridge);

    await fireEvent.click(
      within(await shelf('Your playlists')).getByRole('link', { name: /night shift/i }),
    );

    await waitFor(() => expect(pageTitle()).toBe('Night shift'));
    expect(bridge.requested).toEqual([{ view: 'playlist', id: 'night-shift' }]);
  });

  it('links More to the matching Library tab', async () => {
    await openApp(listener());

    await fireEvent.click(within(await shelf('Liked songs')).getByRole('button', { name: /^More/ }));

    await waitFor(() => expect(pageTitle()).toBe('Library'));
    expect(main().getByRole<HTMLInputElement>('radio', { name: 'Liked songs' }).checked).toBe(true);
  });

  it('offers scroll buttons only when a row has more cards than fit', async () => {
    await openApp();
    const region = within(await shelf('Your playlists'));
    const row = region.getByRole('list');
    expect(region.queryByRole('button', { name: /^Scroll/ })).toBeNull();

    // jsdom has no layout, so give the row a size.
    Object.defineProperty(row, 'clientWidth', { value: 400, configurable: true });
    Object.defineProperty(row, 'scrollWidth', { value: 900, configurable: true });
    const scrollBy = vi.fn();
    row.scrollBy = scrollBy;
    await fireEvent.scroll(row);

    const back = region.getByRole('button', { name: 'Scroll Your playlists back' });
    const forward = region.getByRole('button', { name: 'Scroll Your playlists forward' });
    expect(back.getAttribute('aria-disabled')).toBe('true');
    expect(forward.getAttribute('aria-disabled')).toBe('false');

    await fireEvent.click(back);
    expect(scrollBy).not.toHaveBeenCalled();
    await fireEvent.click(forward);
    expect(scrollBy).toHaveBeenCalledWith({ left: 400 });

    row.scrollLeft = 500;
    await fireEvent.scroll(row);
    expect(back.getAttribute('aria-disabled')).toBe('false');
    expect(forward.getAttribute('aria-disabled')).toBe('true');
    await fireEvent.click(back);
    expect(scrollBy).toHaveBeenLastCalledWith({ left: -400 });
  });

  describe('recommendation rows', () => {
    const [first, second] = tracks();

    function recommended() {
      const bridge = listener();
      bridge.homeRecs = {
        because: { seed: 'Harbor Lights', tracks: [second, first] },
        more: [first],
        rediscover: [second],
      };
      return bridge;
    }

    it('show each row under its title', async () => {
      await openApp(recommended());

      await shelf('Because you played Harbor Lights');
      expect(names('Because you played Harbor Lights')).toEqual([
        'Play Lamplighter, Juno Park',
        'Play Harbor Lights, Mira Sol, Juno Park',
      ]);
      expect(names('More from artists you like')).toHaveLength(1);
      expect(names('Rediscover')).toHaveLength(1);
      // A row is all there is of it, so there is nothing more to open.
      expect(section('Rediscover').queryByRole('button', { name: /^More/ })).toBeNull();
    });

    it('are hidden when they have nothing to show', async () => {
      const bridge = recommended();
      bridge.homeRecs = { because: null, more: [], rediscover: [second] };
      await openApp(bridge);

      await shelf('Rediscover');

      expect(main().queryByRole('region', { name: /^Because you played/ })).toBeNull();
      expect(main().queryByRole('region', { name: 'More from artists you like' })).toBeNull();
    });

    it('play their row from the card pressed', async () => {
      const bridge = recommended();
      await openApp(bridge);

      await fireEvent.click(
        within(await shelf('Because you played Harbor Lights')).getByRole('button', {
          name: /harbor/i,
        }),
      );

      expect(bridge.commands).toContainEqual([
        'playList',
        { kind: 'row', ids: ['t2', 't1'] },
        1,
        't1',
      ]);
    });

    it('stay as they are while Home is open and are asked for again on the next visit', async () => {
      const bridge = recommended();
      await openApp(bridge);
      await shelf('Rediscover');

      bridge.homeRecs = { because: null, more: [first], rediscover: [] };
      bridge.emitHistory({ revision: 1, playedCount: 3 });
      await bridge.likeTrack('t2');
      await waitFor(() =>
        expect(bridge.calls.filter((call) => call === 'getHome').length).toBeGreaterThan(1),
      );

      expect(section('Rediscover').getAllByRole('button', { name: /^Play/ })).toHaveLength(1);
      expect(bridge.calls.filter((call) => call === 'getHomeRecs')).toHaveLength(1);

      await go('Library');
      await go('Home');

      await shelf('More from artists you like');
      expect(main().queryByRole('region', { name: 'Rediscover' })).toBeNull();
      expect(bridge.calls.filter((call) => call === 'getHomeRecs')).toHaveLength(2);
    });

    it('are shown to a library that has nothing else for Home', async () => {
      const bridge = fakeBridge();
      bridge.lists = [];
      bridge.homeRecs = { because: null, more: [], rediscover: [second] };

      render(App, { props: appStores(bridge) });

      await shelf('Rediscover');
      expect(screen.queryByText('Nothing to play yet')).toBeNull();
    });
  });

  it('reserves the chip row above the greeting before Home has answered', async () => {
    const bridge = listener();
    vi.spyOn(bridge, 'getHome').mockReturnValue(new Promise(() => {}));

    await openApp(bridge);

    const heading = main().getByRole('heading', { level: 1 });
    expect(heading.previousElementSibling?.matches('.home-chips')).toBe(true);
    expect(main().queryByRole('group', { name: 'Source' })).toBeNull();
  });

  it('keeps the recommendation rows while a new visit asks for them', async () => {
    const bridge = listener();
    bridge.homeRecs = { because: null, more: [], rediscover: [tracks()[0]] };
    await openApp(bridge);
    await shelf('Rediscover');
    await go('Library');
    const ask = vi.spyOn(bridge, 'getHomeRecs').mockReturnValue(new Promise(() => {}));

    await go('Home');

    await waitFor(() => expect(ask).toHaveBeenCalled());
    expect(main().getByRole('region', { name: 'Rediscover' })).toBeTruthy();
  });

  it('keeps the normal empty state for a connected service', async () => {
    const bridge = fakeBridge();
    bridge.lists = [];
    bridge.accountStatus = 'connected';

    render(App, { props: appStores(bridge) });

    expect(await screen.findByText('Nothing to play yet')).toBeTruthy();
  });

  it('says what went wrong when the shelves cannot be loaded', async () => {
    const bridge = fakeBridge();
    bridge.failCatalog = 'catalog unavailable';

    await openApp(bridge);

    expect((await screen.findByRole('alert')).textContent).toContain('catalog unavailable');
  });
});

describe('Search', () => {
  const topbar = () => within(screen.getByRole('banner'));
  const box = () => topbar().getByRole<HTMLInputElement>('searchbox');
  const chip = (name: string) => main().getByRole<HTMLInputElement>('radio', { name });
  const enter = () => fireEvent.submit(topbar().getByRole('search'));
  const type = (value: string) => fireEvent.input(box(), { target: { value } });
  const heading = (name: string | RegExp) => main().findByRole('heading', { name });

  /** A signed-in bridge. */
  function connected() {
    const bridge = fakeBridge();
    bridge.accountStatus = 'connected';
    return bridge;
  }

  /** A bridge whose search stands at `status`, with nothing found. */
  function standing(status: SearchStatus, filter: SourceFilter = 'all') {
    const bridge = connected();
    bridge.remembered = { query: 'zzz', filter, kind: 'all' };
    bridge.answer = (query, chosen) =>
      searchView(query, chosen, { status, tracks: [] });
    return bridge;
  }

  async function openSearch(bridge = connected()) {
    await openApp(bridge);
    await go('Search');
    await waitFor(() => expect(bridge.calls).toContain('getSearch'));
    return bridge;
  }

  async function openResults(bridge = connected()) {
    await openSearch(bridge);
    await screen.findByRole('region', { name: /^(Songs|Tracks)$/ });
    return bridge;
  }

  it('starts with the search Rust remembers', async () => {
    const bridge = connected();
    bridge.remembered = { query: 'lamp', filter: 'youtube', kind: 'all' };

    await openResults(bridge);

    expect(box().value).toBe('lamp');
    expect(chip(SOURCE_NAMES.youtube).checked).toBe(true);
  });

  it('offers a chip for All and each source, with All chosen first', async () => {
    await openResults();

    expect(
      within(main().getByRole('group', { name: 'Source' }))
        .getAllByRole<HTMLInputElement>('radio')
        .map((radio) => [radio.labels?.[0]?.textContent?.trim(), radio.checked]),
    ).toEqual([
      ['All', true],
      [SOURCE_NAMES.youtube, false],
      ['SoundCloud', false],
      ['Spotify', false],
    ]);
  });

  it('submits on Enter only, never while typing or choosing a chip', async () => {
    const bridge = await openResults();

    await type('ha');
    await fireEvent.click(chip('SoundCloud'));
    await type('har');
    await fireEvent.click(chip(SOURCE_NAMES.youtube));

    expect(bridge.searches).toEqual([]);
    expect(bridge.filterChanges).toEqual(['soundcloud', 'youtube']);
    expect(box().value).toBe('har');

    const notCancelled = await enter();

    expect(notCancelled).toBe(false);
    expect(bridge.searches).toEqual([{ query: 'har', filter: 'youtube' }]);
  });

  it('keeps what is being typed when a result arrives', async () => {
    const bridge = await openResults();
    await type('half typ');

    bridge.emitSearch(searchView('older', 'all', { revision: 9 }));

    expect(box().value).toBe('half typ');
  });

  it('lists each song with its artists, album, length and source badge', async () => {
    await openResults();

    const [first, second] = section('Songs').getAllByRole('listitem');

    for (const text of ['Harbor Lights', 'Mira Sol, Juno Park · Low Tide · 3:21', 'YT']) {
      expect(within(first).getByText(text)).toBeTruthy();
    }
    expect(within(second).getByText('YT')).toBeTruthy();
    expect(main().getByRole('status').textContent?.trim()).toBe('2 songs');
  });

  it('asks Rust to play the live song that was chosen', async () => {
    const bridge = await openResults();

    await fireEvent.click(
      main().getByRole('button', { name: 'Play Harbor Lights by Mira Sol, Juno Park' }),
    );

    expect(bridge.commands).toEqual([['playSearchResult', expect.any(String)]]);
  });

  it('asks for Enter before anything was searched', async () => {
    await openSearch(standing('idle'));

    expect(await heading('Press Enter to search')).toBeTruthy();
  });

  it('says it is searching', async () => {
    await openSearch(standing('loading'));

    expect(await heading('Searching YouTube Music…')).toBeTruthy();
  });

  it('says what to try when nothing is found', async () => {
    await openSearch(standing('noResults'));

    expect(await heading('No matches for “zzz”')).toBeTruthy();
    expect(main().queryByRole('region')).toBeNull();
  });

  it.each([
    ['offline', 'Could not reach YouTube Music', 'internet connection'],
    ['unexpected', 'YouTube Music gave an unexpected answer', 'Three in a row pause'],
  ] as const)('explains %s and submits once on Try again', async (status, title, advice) => {
    const bridge = await openSearch(standing(status));
    expect(await heading(title)).toBeTruthy();
    expect(mainText()).toContain(advice);

    await fireEvent.click(main().getByRole('button', { name: 'Try again' }));

    expect(bridge.searches).toEqual([{ query: 'zzz', filter: 'all' }]);
  });

  it.each([
    ['disconnected', 'Sign in to search YouTube Music', 'Sign in'],
    ['expired', 'Your session expired', 'Log in again'],
  ] as const)('shows %s with its way back in', async (account, title, action) => {
    const bridge = fakeBridge();
    bridge.accountStatus = account;
    await openSearch(bridge);
    expect(await heading(title)).toBeTruthy();
    expect(main().queryByRole('region')).toBeNull();

    await fireEvent.click(main().getByRole('button', { name: action }));
    // Only a first connection is asked about.
    if (account === 'disconnected') {
      expect(bridge.commands).toEqual([]);
      await fireEvent.click(screen.getByRole('button', { name: 'Continue to YouTube Music' }));
    }

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([['signIn']]);
    expect(bridge.searches).toEqual([]);
  });

  it('signs nothing in when the notice is cancelled', async () => {
    const bridge = fakeBridge();
    bridge.accountStatus = 'disconnected';
    await openSearch(bridge);

    await fireEvent.click(await main().findByRole('button', { name: 'Sign in' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it('shows a cool-down in place of the results, with no button', async () => {
    const bridge = connected();
    bridge.youtubeStatus = serviceStatus({
      gate: { state: 'coolingDown', untilMs: Date.now() + 120_000 },
    });

    await openSearch(bridge);

    await waitFor(() => expect(mainText()).toContain('asked Lumen to slow down'));
    expect(mainText()).toContain('until');
    expect(main().queryByRole('region')).toBeNull();
    expect(main().queryByRole('button', { name: /resume|try again/i })).toBeNull();
  });

  it('shows a pause with Resume, which sends no search', async () => {
    const bridge = connected();
    bridge.youtubeStatus = serviceStatus({ gate: { state: 'paused', reason: 'botCheck' } });
    await openSearch(bridge);

    await fireEvent.click(await main().findByRole('button', { name: 'Resume' }));

    expect(mainText()).toContain('Check your account in a browser first');
    expect(main().queryByRole('region')).toBeNull();
    expect(bridge.commands).toEqual([['resumeYoutube']]);
    expect(bridge.searches).toEqual([]);
  });

  it('reads blocked as waiting for Enter once nothing blocks', async () => {
    await openSearch(standing('blocked'));

    expect(await heading('Press Enter to search')).toBeTruthy();
  });

  it('comes back to the same search after another view', async () => {
    await openResults();
    await type('ferry');
    await fireEvent.click(chip('SoundCloud'));
    await enter();

    await go('Library');
    await go('Search');

    await waitFor(() => expect(box().value).toBe('ferry'));
    expect(chip('SoundCloud').checked).toBe(true);
  });
});

describe('Library', () => {
  async function openLibrary(bridge = fakeBridge()) {
    const app = await openApp(bridge);
    await go('Library');
    return app;
  }

  it('lists the local playlists from Rust', async () => {
    const bridge = fakeBridge();
    bridge.lists.push({ id: 'p2', name: 'Tunnel mixes', entries: [] });
    await openLibrary(bridge);

    const region = await screen.findByRole('region', { name: 'Playlists' });

    expect(within(region).getAllByRole('link')).toHaveLength(2);
  });

  it('opens a playlist through Rust', async () => {
    const bridge = fakeBridge();
    bridge.lists.push({ id: 'p2', name: 'Tunnel mixes', entries: [] });
    await openLibrary(bridge);

    await fireEvent.click(await section('Playlists').findByRole('link', { name: /tunnel mixes/i }));

    await waitFor(() => expect(pageTitle()).toBe('Tunnel mixes'));
    expect(bridge.requested.at(-1)).toEqual({ view: 'playlist', id: 'p2' });
  });

  it('says so when there are no playlists', async () => {
    const bridge = fakeBridge();
    bridge.lists = [];
    render(App, { props: appStores(bridge) });
    await sidebar().findByText('No playlists yet');

    await go('Library');

    expect(await screen.findByText('Your library is empty')).toBeTruthy();
  });

  it('offers chips for the kinds and the sources, a sort and a layout choice', async () => {
    await openLibrary();

    expect(screen.getAllByRole('radio', { name: 'All' }).at(-1)).toBeTruthy();
    const checked = screen
      .getAllByRole('radio')
      .filter((radio) => (radio as HTMLInputElement).checked);
    expect(checked).toHaveLength(1);
    expect((checked.at(-1) as HTMLElement).getAttribute('value')).toBe('all');
    expect(main().getByRole('group', { name: 'Show your library' })).toBeTruthy();
    expect(main().getByRole('group', { name: 'Filter by source' })).toBeTruthy();
    for (const name of [/YouTube\s+Music/, 'SoundCloud', 'Spotify']) {
      expect(main().getByRole('button', { name }).getAttribute('aria-pressed')).toBe('false');
    }
    expect(main().getByRole('button', { name: 'Sort: Newest first' })).toBeTruthy();
    expect(main().getByRole('button', { name: 'Show the library as a list' })).toBeTruthy();
  });

  it('switches between the grid and the list, and takes a new sort', async () => {
    const bridge = fakeBridge();
    bridge.lists.push({ id: 'p2', name: 'Tunnel mixes', entries: [] });
    await openLibrary(bridge);

    // In the grid every playlist is a card.
    expect(within(await screen.findByRole('region', { name: 'Playlists' })).getAllByRole('link')).toHaveLength(
      2,
    );

    // The list view keeps the links.
    await fireEvent.click(main().getByRole('button', { name: 'Show the library as a list' }));
    expect(within(await screen.findByRole('region', { name: 'Playlists' })).getAllByRole('link')).toHaveLength(
      2,
    );
    expect(main().getByRole('button', { name: 'Show the library as a grid' })).toBeTruthy();

    // The sort menu opens from the button and closes when a sort is chosen.
    await fireEvent.click(main().getByRole('button', { name: 'Sort: Newest first' }));
    await main().findByRole('menuitem', { name: 'A to Z' });
    await fireEvent.click(main().getByRole('menuitem', { name: 'A to Z' }));
    expect(main().queryByRole('menuitem')).toBeNull();
    expect(main().getByRole('button', { name: 'Sort: A to Z' })).toBeTruthy();
  });

  it('filters its sections by the source chip, with the import along', async () => {
    const bridge = fakeBridge();
    bridge.lists[0].importedFrom = 'soundcloud';
    bridge.soundcloud.account = 'connected';
    await openLibrary(bridge);

    await fireEvent.click(main().getByRole('button', { name: /YouTube\s+Music/ }));
    expect(
      main().getByRole('button', { name: /YouTube\s+Music/ }).getAttribute('aria-pressed'),
    ).toBe('true');
    expect(main().queryByRole('region', { name: 'Playlists' })).toBeNull();

    await fireEvent.click(main().getByRole('button', { name: 'SoundCloud' }));
    expect(main().getByRole('button', { name: 'SoundCloud' }).getAttribute('aria-pressed')).toBe('true');
    expect(main().queryByText('Import from SoundCloud')).toBeTruthy();
    expect(await screen.findByRole('link', { name: 'Night shift, playlist from SoundCloud' })).toBeTruthy();
  });
});

describe('catalog views', () => {
  it('ask Rust once per visit and never poll', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { bridge } = await openApp();
      await screen.findByRole('region', { name: 'Your playlists' });

      await vi.advanceTimersByTimeAsync(60_000);

      expect(bridge.calls.filter((call) => call === 'getHome')).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('Settings', () => {
  it('opens from the top bar through Rust with its sections', async () => {
    const { bridge } = await openApp();

    await go('Settings');

    expect(bridge.requested.at(-1)).toEqual({ view: 'settings' });
    for (const name of ['Accounts', 'Playback', 'About']) {
      expect(main().getByRole('region', { name })).toBeTruthy();
    }
    const accounts = within(main().getByRole('region', { name: 'Accounts' }));
    expect(await accounts.findByRole('region', { name: 'YouTube Music' })).toBeTruthy();
    expect(accounts.getByRole('region', { name: 'Spotify import' })).toBeTruthy();
  });

  it('goes back to another page and returns', async () => {
    const { bridge } = await openApp();

    await go('Settings');
    await go('Library');
    await go('Settings');

    expect(bridge.requested.slice(-3)).toEqual([
      { view: 'settings' },
      { view: 'library' },
      { view: 'settings' },
    ]);
  });
});
