// Likes and history, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { appStores, deferred, fakeBridge, playerState, tracks, showSearch } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const bar = () => within(screen.getByRole('region', { name: 'Player' }));

function connected() {
  const bridge = fakeBridge();
  bridge.accountStatus = 'connected';
  return bridge;
}

async function openApp(bridge = connected()) {
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: /^night shift, playlist$/i });
  await waitFor(() => expect(bridge.calls).toContain('getLibrarySummary'));
  return bridge;
}

async function go(name: 'Search' | 'Library') {
  await (name === 'Search' ? showSearch() : fireEvent.click(sidebar().getByRole('link', { name })));
  await waitFor(() => expect(screen.getByRole('heading', { level: 1 }).textContent).toBe(name));
}

const heart = (scope: ReturnType<typeof within>, title: string) =>
  scope.getByRole('button', { name: `Like ${title}` });
const pressed = (button: HTMLElement) => button.getAttribute('aria-pressed');

async function openResults(bridge = connected()) {
  await openApp(bridge);
  await go('Search');
  await screen.findByRole('region', { name: 'Songs' });
  return bridge;
}

describe('hearts', () => {
  it('shows a heart on each search result, pressed for the liked ones', async () => {
    const bridge = connected();
    bridge.likedIds = ['t2'];

    await openResults(bridge);

    await waitFor(() => expect(pressed(heart(main(), 'Lamplighter'))).toBe('true'));
    expect(pressed(heart(main(), 'Harbor Lights'))).toBe('false');
    // Home's shelf asked about its own songs first; each song is asked about once.
    expect(bridge.likedAsked.flat().sort()).toEqual(['t1', 't2']);
  });

  it('likes through Rust and shows it when the event arrives', async () => {
    const bridge = await openResults();

    await fireEvent.click(heart(main(), 'Harbor Lights'));

    expect(bridge.commands).toEqual([['likeTrack', 't1']]);
    await waitFor(() => expect(pressed(heart(main(), 'Harbor Lights'))).toBe('true'));
  });

  it('does not play the song when its heart is pressed', async () => {
    const bridge = await openResults();

    await fireEvent.click(heart(main(), 'Harbor Lights'));

    expect(bridge.commands.some(([name]) => name === 'playSearchResult')).toBe(false);
  });

  it('keeps the player bar and the results in step through the event', async () => {
    const bridge = await openResults();
    bridge.emitPlayer(playerState());
    await bar().findByText('Harbor Lights');

    await fireEvent.click(heart(bar(), 'Harbor Lights'));

    await waitFor(() => expect(pressed(heart(bar(), 'Harbor Lights'))).toBe('true'));
    expect(pressed(heart(main(), 'Harbor Lights'))).toBe('true');

    await fireEvent.click(heart(main(), 'Harbor Lights'));

    await waitFor(() => expect(pressed(heart(bar(), 'Harbor Lights'))).toBe('false'));
    expect(bridge.commands.map(([name]) => name)).toEqual(['likeTrack', 'unlikeTrack']);
  });

  it('has no heart for a local file', async () => {
    const bridge = await openApp();

    bridge.emitPlayer(
      playerState({ current: { key: 1, track: { ...tracks()[0], sources: [] }, autoplay: false, alone: false } }),
    );
    await bar().findByText('Harbor Lights');

    expect(bar().queryByRole('button', { name: /^Like / })).toBeNull();
  });

  it('says why a like was refused', async () => {
    const bridge = await openResults();
    bridge.failCommands = 'the library was made by a newer Lumen';

    await fireEvent.click(heart(main(), 'Harbor Lights'));

    expect((await screen.findByRole('alert')).textContent).toContain('newer Lumen');
  });
});

describe('Library', () => {
  const part = (name: string) => main().getByRole<HTMLInputElement>('radio', { name });

  async function openLibrary(bridge = connected()) {
    await openApp(bridge);
    await go('Library');
    await screen.findByRole('region', { name: 'Playlists' });
    return bridge;
  }

  it('lists the liked songs as Rust sends them, newest like first', async () => {
    const bridge = connected();
    bridge.likedIds = ['t2', 't1'];
    bridge.rowsById.set('t1', tracks()[0]);
    bridge.rowsById.set('t2', tracks()[1]);
    await openLibrary(bridge);

    await fireEvent.click(part('Liked songs'));

    const table = await main().findByRole('table', { name: /Liked songs/ });
    await within(table).findByText('Lamplighter');
    const rows = within(table).getAllByRole('row').slice(1);
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining('Lamplighter'),
      expect.stringContaining('Harbor Lights'),
    ]);
    expect(bridge.calls).toContain('getLikedSlice');
  });

  it('plays a liked song through the liked list, by its place and id', async () => {
    const bridge = connected();
    bridge.likedIds = ['t1'];
    bridge.rowsById.set('t1', tracks()[0]);
    await openLibrary(bridge);
    await fireEvent.click(part('Liked songs'));

    await fireEvent.click(await main().findByRole('button', { name: /^Play Harbor Lights/ }));

    expect(bridge.commands).toEqual([['playList', { kind: 'liked' }, 0, 't1']]);
  });

  it('drops a song from the liked list when it is unliked', async () => {
    const bridge = connected();
    bridge.likedIds = ['t1'];
    bridge.rowsById.set('t1', tracks()[0]);
    await openLibrary(bridge);
    await fireEvent.click(part('Liked songs'));
    await within(await main().findByRole('table')).findByText('Harbor Lights');

    await fireEvent.click(heart(main(), 'Harbor Lights'));

    expect(await main().findByText('No liked songs yet')).toBeTruthy();
    expect(bridge.commands).toEqual([['unlikeTrack', 't1']]);
  });

  it('lists the songs played, the latest first, and says so when there are none', async () => {
    const bridge = connected();
    bridge.played = [tracks()[1], tracks()[0]];
    await openApp(bridge);

    // Home's Listen again shelf is the way to the library's full list.
    const listenAgain = await screen.findByRole('region', { name: 'Listen again' });
    await fireEvent.click(within(listenAgain).getByRole('button', { name: /^More/ }));

    const table = await main().findByRole('table', { name: /Recently played/ });
    await within(table).findByText('Lamplighter');
    expect(within(table).getAllByRole('row')).toHaveLength(3);
    expect(bridge.calls).toContain('getRecentSlice');

    // With none played, the list says so.
    bridge.played = [];
    bridge.emitHistory({ revision: 1, playedCount: 0 });
    expect(await main().findByText('Nothing played yet')).toBeTruthy();
  });

  it.each([
    ['Liked songs', 'getLikedSlice'],
    ['Recently played', 'getRecentSlice'],
  ] as const)('keeps the length and place of %s while it reloads', async (name, command) => {
    const ROW = 56;
    const bridge = connected();
    const ids = Array.from({ length: 400 }, (_, at) => `s${at}`);
    bridge.likedIds = ids;
    bridge.played = ids.map((id) => ({ ...tracks()[0], id, title: `Song ${id}` }));
    for (const row of bridge.played) bridge.rowsById.set(row.id, row);
    await openApp(bridge);
    if (name === 'Liked songs') {
      // The library grid is on the Library page, behind the chips.
      await go('Library');
      await fireEvent.click(part(name));
    } else {
      // Home's Listen again shelf is the way into the full recent list.
      const listenAgain = await screen.findByRole('region', { name: 'Listen again' });
      await fireEvent.click(within(listenAgain).getByRole('button', { name: /^More/ }));
    }
    await within(await main().findByRole('table')).findByText('Song s0');
    const scroller = screen.getByRole('main').querySelector('[data-scroller]') as HTMLElement;
    const table = () => within(main().getByRole('table'));
    const body = () => table().getAllByRole('rowgroup')[1];
    Object.defineProperty(scroller, 'clientHeight', { value: 10 * ROW, configurable: true });
    body().getBoundingClientRect = () => new DOMRect(0, -300 * ROW);
    await fireEvent.scroll(scroller);
    await table().findByText('Song s300');
    const answer = bridge[command];
    const slow = deferred<undefined>();
    const asked: number[] = [];
    bridge[command] = async (offset, limit) => {
      asked.push(offset);
      await slow.promise;
      return answer(offset, limit);
    };

    // The first song leaves the list.
    bridge.played = bridge.played.slice(1);
    if (command === 'getLikedSlice') await bridge.unlikeTrack('s0');
    else bridge.emitHistory({ revision: 1000, playedCount: 399 });

    // The new length is still on its way: nothing collapses or goes to the top.
    await waitFor(() => expect(asked.length).toBeGreaterThan(0));
    expect(asked).not.toContain(0);
    expect(main().getByRole('table').getAttribute('aria-rowcount')).toBe('401');
    expect(body().style.height).toBe(`${400 * ROW}px`);

    slow.resolve(undefined);

    // The old rows stay until the new ones come, then the new length shows.
    await waitFor(() =>
      expect(main().getByRole('table').getAttribute('aria-rowcount')).toBe('400'),
    );
    await table().findByText('Song s301');
    const updatedRow = table()
      .getAllByRole('row')
      .find((each) => each.getAttribute('aria-rowindex') === '302');
    expect(updatedRow && within(updatedRow).getByText('Song s301')).toBeTruthy();
  });

  it('reports a library it could not open, and leaves the rest working', async () => {
    const bridge = connected();
    bridge.problem = 'the library was made by a newer Lumen';

    await openLibrary(bridge);

    expect((await main().findByRole('alert')).textContent).toContain('left the file as it was');
    expect(main().getByRole('region', { name: 'Playlists' })).toBeTruthy();
  });
});
