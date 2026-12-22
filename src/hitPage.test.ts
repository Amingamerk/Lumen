// Opening an album, artist or playlist from the Search view, driven through the whole app
// against the fake Rust side: what presses, where the click goes and what the page shows.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import type { HitPage, HitRow, SearchKind, SearchView, SourceFilter, TrackRow } from './lib/ipc';
import {
  appStores,
  deferred,
  fakeBridge,
  playerState,
  searchView,
  tracks,
  showSearch,
} from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));

function pageHeader(): HTMLElement {
  const found = main().getByRole('heading', { level: 1 }).closest('header');
  if (!found) throw new Error('the page has no header');
  return found;
}

function pictureIn(header: HTMLElement): HTMLImageElement {
  const found = header.querySelector('img');
  if (!found) throw new Error('the header shows no picture');
  return found;
}

const hit = (overrides: Partial<HitRow> & Pick<HitRow, 'id' | 'kind' | 'title'>): HitRow => ({
  by: [],
  detail: null,
  hasArt: true,
  openable: true,
  ...overrides,
});

const album = hit({ id: 'a1', kind: 'album', title: 'Night Market', by: ['Ada Brook'] });
const artist = hit({ id: 'r1', kind: 'artist', title: 'Ada Brook' });
const closed = hit({ id: 'p9', kind: 'playlist', title: 'Closed Mix', openable: false });

const albumPage = (overrides: Partial<HitPage> = {}): HitPage => ({
  hit: album,
  status: 'ready',
  tracks: tracks(),
  ...overrides,
});

/** Eleven songs, on Blue Moon on every second row. */
function manyTracks(count: number): TrackRow[] {
  return Array.from({ length: count }, (_, at) => ({
    id: `t${at + 1}`,
    title: `Song ${at + 1}`,
    artists: ['Ada Brook'],
    album: at % 2 ? 'Blue Moon' : null,
    durationMs: 180_000 + at * 1_000,
    hasArt: at % 3 === 0,
    sources: [{ source: 'youtube', badge: 'YT' }],
  }));
}

function answer(query: string, filter: SourceFilter, kind: SearchKind): SearchView {
  return searchView(query, filter, {
    kind,
    top: { best: artist, songs: [] },
    tracks: [],
    albums: [album],
    artists: [artist],
    playlists: [closed],
  });
}

async function openSearch() {
  const bridge = fakeBridge();
  bridge.accountStatus = 'connected';
  bridge.answer = answer;
  bridge.remembered = { query: 'ada', filter: 'all', kind: 'all' };
  bridge.pages = { a1: albumPage(), r1: albumPage({ hit: artist }) };
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  await showSearch();
  await screen.findByRole('region', { name: 'Top result' });
  return bridge;
}

describe('Opening a search hit', () => {
  it('opens Settings from a page YouTube Music is not asked for', async () => {
    const bridge = await openSearch();
    bridge.pages.a1 = albumPage({ status: 'blocked', tracks: [] });
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await screen.findByRole('heading', { name: 'YouTube Music is paused or disconnected' });

    await fireEvent.click(main().getByRole('button', { name: 'Open Settings' }));

    expect(bridge.requested.at(-1)).toEqual({ view: 'settings' });
    expect(await main().findByRole('region', { name: 'Accounts' })).toBeTruthy();
  });

  it('presses on an album row, and asks Rust for its page only then', async () => {
    const bridge = await openSearch();
    expect(bridge.hitPageAsks).toEqual([]);

    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));

    await screen.findByRole('heading', { level: 1, name: 'Night Market' });
    expect(bridge.requested.at(-1)).toEqual({ view: 'hit', id: 'a1' });
    expect(bridge.hitPageAsks).toEqual(['a1']);
  });

  it('lists the songs of the page, which can be played and queued', async () => {
    const bridge = await openSearch();
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    const songs = await screen.findByRole('region', { name: 'Songs' });

    await fireEvent.click(
      within(songs).getByRole('button', { name: 'Play Harbor Lights by Mira Sol, Juno Park' }),
    );
    await fireEvent.click(
      within(songs).getByRole('button', { name: 'Queue Harbor Lights to play next' }),
    );

    const names = bridge.commands.map(([name]) => name);
    expect(names).not.toContain('playSearchResult');
    expect(names).toContain('queueTrack');
    expect(bridge.commands.find(([name]) => name === 'playHitPage')).toEqual([
      'playHitPage',
      'a1',
      0,
      't1',
    ]);
    expect(sidebar().queryAllByRole('link', { current: 'page' })).toHaveLength(0);
  });

  it("tints an album page with its cover's colour once the picture has loaded", async () => {
    const bridge = await openSearch();
    bridge.artworkColors = { a1: '#ffeb3b' };
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await main().findByRole('heading', { level: 1, name: 'Night Market' });
    const header = pageHeader();
    expect(header.getAttribute('data-tone')).toMatch(/^[0-5]$/);
    expect(bridge.artworkColorAsks).toEqual([]);

    await fireEvent.load(pictureIn(header));

    await waitFor(() => expect(header.style.getPropertyValue('--glow')).toMatch(/^#[0-9a-f]{6}$/));
    // Yellow is too bright for light text, so it is darkened.
    expect(header.style.getPropertyValue('--glow')).not.toBe('#ffeb3b');
    expect(bridge.artworkColorAsks).toEqual(['a1']);
  });

  it('tints an artist page with its cover colour once the picture has loaded', async () => {
    const bridge = await openSearch();
    bridge.artworkColors = { r1: '#2b4a6e' };
    await fireEvent.click(
      within(screen.getByRole('region', { name: 'Top result' })).getByRole('button', { name: 'Open Ada Brook' }),
    );
    await main().findByRole('heading', { level: 1, name: 'Ada Brook' });
    const header = pageHeader();
    expect(header.getAttribute('data-tone')).toMatch(/^[0-5]$/);

    await fireEvent.load(pictureIn(header));

    await waitFor(() => expect(header.style.getPropertyValue('--glow')).toMatch(/^#[0-9a-f]{6}$/));
    // The blue is dark enough for light text, so it is not darkened.
    expect(header.style.getPropertyValue('--glow')).toBe('#2b4a6e');
    expect(bridge.artworkColorAsks).toEqual(['r1']);
  });

  it('opens the page of the Top result card too', async () => {
    const bridge = await openSearch();
    const top = within(screen.getByRole('region', { name: 'Top result' }));

    await fireEvent.click(top.getByRole('button', { name: 'Open Ada Brook' }));

    await screen.findByRole('heading', { level: 1, name: 'Ada Brook' });
    expect(bridge.hitPageAsks).toEqual(['r1']);
  });

  it('shows a hit with no page as plain text that nothing presses', async () => {
    const bridge = await openSearch();
    const row = main().getByText('Closed Mix').closest('li') as HTMLElement;

    expect(within(row).queryByRole('button')).toBeNull();
    expect(within(row).queryByRole('link')).toBeNull();
    await fireEvent.click(row);
    expect(bridge.requested.filter((route) => route.view === 'hit')).toEqual([]);
    expect(bridge.hitPageAsks).toEqual([]);
  });

  it('goes back to the search', async () => {
    await openSearch();
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Back to search' }));

    await screen.findByRole('region', { name: 'Top result' });
  });

  it('says so while loading and when there is nothing to list', async () => {
    const bridge = await openSearch();
    const wait = deferred<undefined>();
    bridge.beforeHitPage = () => wait.promise;
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));

    await screen.findByRole('heading', { name: 'Loading the songs…' });
    bridge.pages.a1 = albumPage({ status: 'empty', tracks: [] });
    wait.resolve(undefined);

    await screen.findByRole('heading', { name: 'No songs here' });
  });

  it('says why a page could not be loaded and asks again on request', async () => {
    const bridge = await openSearch();
    bridge.pages.a1 = albumPage({ status: 'offline', tracks: [] });
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await screen.findByRole('heading', { name: 'Could not reach YouTube Music' });

    bridge.pages.a1 = albumPage();
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));

    await screen.findByRole('region', { name: 'Songs' });
    expect(bridge.hitPageAsks).toEqual(['a1', 'a1']);
    expect(bridge.hitPageRetries).toEqual([false, true]);
  });

  it('offers a retry while YouTube Music is not asked, and reopening asks only for the held failure', async () => {
    const bridge = await openSearch();
    bridge.pages.a1 = albumPage({ status: 'blocked', tracks: [] });
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await screen.findByRole('heading', { name: 'YouTube Music is paused or disconnected' });
    expect(screen.getByRole('main').textContent).toContain('Settings says why.');
    expect(screen.getByRole('main').textContent).not.toContain('sidebar');

    await fireEvent.click(screen.getByRole('button', { name: 'Back to search' }));
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await screen.findByRole('heading', { name: 'YouTube Music is paused or disconnected' });
    // Rust holds the failure; only a click asks the service again.
    expect(bridge.hitPageRetries).toEqual([false, false]);

    bridge.pages.a1 = albumPage();
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));

    await screen.findByRole('region', { name: 'Songs' });
    expect(bridge.hitPageRetries).toEqual([false, false, true]);
  });

  it('keeps the answer of another page from replacing this one', async () => {
    const bridge = await openSearch();
    const slow = deferred<undefined>();
    bridge.beforeHitPage = () => slow.promise;
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await waitFor(() => expect(bridge.hitPageAsks).toEqual(['a1']));

    await fireEvent.click(await screen.findByRole('button', { name: 'Back to search' }));
    bridge.beforeHitPage = null;
    await fireEvent.click(
      within(await screen.findByRole('region', { name: 'Top result' })).getByRole('button', {
        name: 'Open Ada Brook',
      }),
    );
    await screen.findByRole('heading', { level: 1, name: 'Ada Brook' });
    slow.resolve(undefined);

    await waitFor(() =>
      expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Ada Brook'),
    );
  });

  it('plays a page from its head, and shuffles as its head asks', async () => {
    const bridge = await openSearch();
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await screen.findByRole('heading', { level: 1, name: 'Night Market' });

    await fireEvent.click(main().getByRole('button', { name: 'Play Night Market' }));
    await fireEvent.click(main().getByRole('button', { name: 'Shuffle' }));

    expect(bridge.commands).toEqual([
      ['playHitPage', 'a1', 0, 't1'],
      ['toggleShuffle'],
    ]);
    expect(main().getByRole('button', { name: 'Shuffle' }).getAttribute('aria-pressed')).toBe('false');

    bridge.emitPlayer(playerState({ revision: 5, shuffle: true }));
    await waitFor(() =>
      expect(main().getByRole('button', { name: 'Shuffle' }).getAttribute('aria-pressed')).toBe('true'),
    );
  });

  it('plays a later song of a page from its place on the page', async () => {
    const bridge = await openSearch();
    bridge.pages.a1 = albumPage({ tracks: manyTracks(4) });
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    const songs = await screen.findByRole('region', { name: 'Songs' });

    await fireEvent.click(
      await within(songs).findByRole('button', { name: 'Play Song 3 by Ada Brook' }),
    );

    expect(bridge.commands).toEqual([['playHitPage', 'a1', 2, 't3']]);
  });

  it('plays a page from its first playable song, at that song\u2019s place', async () => {
    const bridge = await openSearch();
    const songs = manyTracks(3);
    songs[0].unplayable = 'gone';
    bridge.pages.a1 = albumPage({ tracks: songs });
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await screen.findByRole('region', { name: 'Songs' });

    await fireEvent.click(main().getByRole('button', { name: 'Play Night Market' }));

    expect(bridge.commands).toEqual([['playHitPage', 'a1', 1, 't2']]);
  });

  it('offers a radio from a page behind its more button', async () => {
    const bridge = await openSearch();
    await fireEvent.click(main().getByRole('link', { name: 'Open Night Market' }));
    await screen.findByRole('heading', { level: 1, name: 'Night Market' });

    await fireEvent.click(main().getByRole('button', { name: 'More options for Night Market' }));

    await fireEvent.click(
      await screen.findByRole('menuitem', { name: 'Start radio from Harbor Lights' }),
    );

    expect(bridge.commands).toEqual([['startRadio', 't1']]);
  });

  it('lists an artist\u2019s popular songs, five first and ten after Show more', async () => {
    const bridge = await openSearch();
    bridge.pages.r1 = albumPage({ hit: artist, tracks: manyTracks(11) });
    await fireEvent.click(
      within(screen.getByRole('region', { name: 'Top result' })).getByRole('button', { name: 'Open Ada Brook' }),
    );
    const popular = await screen.findByRole('region', { name: 'Popular' });
    const rows = () => within(popular).getAllByRole('row');

    await waitFor(() => expect(rows()).toHaveLength(5));
    await fireEvent.click(within(popular).getByRole('button', { name: 'Play Song 1 by Ada Brook' }));
    expect(bridge.commands).toEqual([['playHitPage', 'r1', 0, 't1']]);

    await fireEvent.click(within(popular).getByRole('button', { name: 'Show more popular songs' }));

    await waitFor(() => expect(rows()).toHaveLength(10));
    await fireEvent.click(within(popular).getByRole('button', { name: 'Show less popular songs' }));

    await waitFor(() => expect(rows()).toHaveLength(5));
  });

  it('lists the albums of an artist, and plays a pressed album\u2019s top song', async () => {
    const bridge = await openSearch();
    bridge.pages.r1 = albumPage({ hit: artist, tracks: manyTracks(11) });
    await fireEvent.click(
      within(screen.getByRole('region', { name: 'Top result' })).getByRole('button', { name: 'Open Ada Brook' }),
    );

    const discs = await screen.findByRole('region', { name: 'Discography' });
    expect(within(discs).getByRole('heading', { level: 2, name: 'Discography' })).toBeTruthy();

    await fireEvent.click(within(discs).getByRole('button', { name: 'Play Blue Moon' }));

    expect(bridge.commands).toEqual([['playHitPage', 'r1', 0, 't2', undefined, 'Blue Moon']]);
  });

  it('plays an album of an artist from its first playable song', async () => {
    const bridge = await openSearch();
    const songs = manyTracks(11);
    songs[1].unplayable = 'gone';
    bridge.pages.r1 = albumPage({ hit: artist, tracks: songs });
    await fireEvent.click(
      within(screen.getByRole('region', { name: 'Top result' })).getByRole('button', { name: 'Open Ada Brook' }),
    );
    const discs = await screen.findByRole('region', { name: 'Discography' });

    await fireEvent.click(within(discs).getByRole('button', { name: 'Play Blue Moon' }));

    expect(bridge.commands).toEqual([['playHitPage', 'r1', 1, 't4', undefined, 'Blue Moon']]);
  });

  it('does not offer to play an album of which no song can play', async () => {
    const bridge = await openSearch();
    const songs = manyTracks(5);
    for (const song of songs) if (song.album) song.unplayable = 'gone';
    bridge.pages.r1 = albumPage({ hit: artist, tracks: songs });
    await fireEvent.click(
      within(screen.getByRole('region', { name: 'Top result' })).getByRole('button', { name: 'Open Ada Brook' }),
    );
    const discs = await screen.findByRole('region', { name: 'Discography' });

    expect(within(discs).getByText('Blue Moon')).toBeTruthy();
    expect(within(discs).queryByRole('button', { name: 'Play Blue Moon' })).toBeNull();
  });
});
