// The playlist page, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import { appStores, deferred, fakeBridge, playerState, trackSlice } from './lib/testing';

/** Matches ROW_HEIGHT; the viewport fits ten rows. */
const ROW = 56;
const VIEWPORT = 10 * ROW;
/** Rows in view, one partly in view, and eight spare on each side. */
const MOST_ROWS = 10 + 1 + 2 * 8;

const main = () => within(screen.getByRole('main'));

function inMain(selector: string): HTMLElement {
  const found = screen.getByRole('main').querySelector<HTMLElement>(selector);
  if (!found) throw new Error(`nothing matches ${selector}`);
  return found;
}

/** The line under the title, its parts spaced as the eye sees them. */
const meta = () =>
  [...inMain('.hero-meta').children]
    .map((part) => part.textContent?.trim().replace(/\s+/g, ' '))
    .join(' ');

async function openPlaylist(count: number, bridge = fakeBridge(), durationMs = 201_000) {
  bridge.lists[0].entries = trackSlice(0, count, count).tracks.map((track) => ({
    ...track,
    durationMs,
  }));
  const view = render(App, {
    props: appStores(bridge),
  });
  await fireEvent.click(
    await screen.findByRole('link', { name: /^night shift, playlist/i }),
  );
  await main().findByRole('heading', { level: 1, name: 'Night shift' });
  return { ...view, bridge };
}

/** The data rows in the DOM, without the column headings. */
const rows = () =>
  main()
    .queryAllByRole('row')
    .filter((row) => row.getAttribute('aria-rowindex') !== '1');
const row = (position: number) =>
  rows().find((each) => each.getAttribute('aria-rowindex') === String(position + 1));
function inRow(position: number) {
  const found = row(position);
  if (!found) throw new Error(`row ${position} is not drawn`);
  return within(found);
}

/** jsdom has no layout, so give the scroller a size and scroll it by hand. */
async function scrollTo(scrolled: number) {
  const scroller = inMain('[data-scroller]');
  const body = main().getAllByRole('rowgroup')[1];
  Object.defineProperty(scroller, 'clientHeight', { value: VIEWPORT, configurable: true });
  body.getBoundingClientRect = () => new DOMRect(0, -scrolled);
  await fireEvent.scroll(scroller);
}

describe('playlist page', () => {
  it('heads the page with a cover, the track count and the length', async () => {
    await openPlaylist(5000);

    const text = inMain('header').textContent?.replace(/\s+/g, ' ');
    expect(text).toContain('Playlist');
    expect(text).toContain('5,000 tracks');
    expect(text).toContain('279 hr 10 min');
  });

  it('leaves out the total length when every song length is unknown', async () => {
    await openPlaylist(2, fakeBridge(), 0);

    expect(inMain('.hero-label').textContent?.trim()).toBe('Playlist');
    expect(meta()).toBe('2 tracks');
  });

  it('marks the total as partial when some song lengths are unknown', async () => {
    const bridge = fakeBridge();
    bridge.lists[0].entries = trackSlice(0, 3, 3).tracks.map((track, at) => ({
      ...track,
      durationMs: at === 1 ? 0 : 201_000,
    }));
    render(App, { props: appStores(bridge) });
    await fireEvent.click(await screen.findByRole('link', { name: /^night shift, playlist$/i }));
    await main().findByRole('heading', { level: 1, name: 'Night shift' });

    expect(meta()).toBe('3 tracks · at least 7 min');
  });

  it('lights the backdrop with the colour of the cover', async () => {
    await openPlaylist(2);

    const tone = inMain('header .art').getAttribute('data-tone');
    expect(tone).toMatch(/^[0-5]$/);
    expect(inMain('header').getAttribute('data-tone')).toBe(tone);
  });

  it("tints the backdrop with the cover's own colour once its picture has loaded", async () => {
    const bridge = fakeBridge();
    const cover = bridge.lists[0].entries.find((entry) => entry.hasArt)?.id ?? '';
    expect(cover).not.toBe('');
    bridge.artworkColors = { [cover]: '#2b4a6e' };
    await openPlaylist(2, bridge);
    const header = inMain('header');
    // Nothing to take a colour from before the thumbnail is there.
    expect(bridge.artworkColorAsks).toEqual([]);
    expect(header.style.getPropertyValue('--glow')).toBe('');

    await fireEvent.load(inMain('header img'));

    await waitFor(() => expect(header.style.getPropertyValue('--glow')).toBe('#2b4a6e'));
    expect(header.style.getPropertyValue('--ground')).toMatch(/^#[0-9a-f]{6}$/);
    expect(bridge.artworkColorAsks).toEqual([cover]);
  });

  it('asks for the colour once, and keeps the placeholder tone while Rust knows none', async () => {
    const { bridge } = await openPlaylist(2);
    const header = inMain('header');

    await fireEvent.load(inMain('header img'));
    await fireEvent.load(inMain('header img'));

    await waitFor(() => expect(bridge.artworkColorAsks).toHaveLength(1));
    expect(header.style.getPropertyValue('--glow')).toBe('');
    expect(header.getAttribute('data-tone')).toMatch(/^[0-5]$/);
  });

  it('lists index, title, artists, album, length and source badges', async () => {
    await openPlaylist(2);
    await waitFor(() => expect(rows()).toHaveLength(2));

    expect(
      main()
        .getAllByRole('columnheader')
        .map((cell) => cell.textContent?.trim()),
    ).toEqual(['#', 'Title', 'Album', 'Date added', 'Source', 'Duration']);
    for (const text of ['2', 'Track 2', 'Mira Sol, Juno Park', 'Low Tide', '3:21', 'YT']) {
      expect(inRow(2).getByText(text)).toBeTruthy();
    }
    expect(main().getByRole('table', { name: 'Songs' }).getAttribute('aria-rowcount')).toBe('3');
  });

  it('asks Rust for the first page only and draws only the rows near the view', async () => {
    const { bridge } = await openPlaylist(5000);
    await waitFor(() => expect(row(1)).toBeTruthy());

    await scrollTo(0);

    expect(bridge.slices).toEqual([{ id: 'night-shift', offset: 0, limit: 50 }]);
    expect(rows()).toHaveLength(18);
    expect(main().getByRole('table').getAttribute('aria-rowcount')).toBe('5001');
  });

  it('keeps the rows bounded at the middle and at track 5,000', async () => {
    const { bridge } = await openPlaylist(5000);
    await waitFor(() => expect(row(1)).toBeTruthy());

    await scrollTo(2500 * ROW);
    await waitFor(() => expect(main().getByText('Track 2501')).toBeTruthy());
    expect(rows().length).toBeLessThanOrEqual(MOST_ROWS);
    expect(row(1)).toBeUndefined();

    await scrollTo(5000 * ROW - VIEWPORT);
    await waitFor(() => expect(main().getByText('Track 5000')).toBeTruthy());
    expect(rows().length).toBeLessThanOrEqual(MOST_ROWS);
    expect(inRow(5000).getByText('5,000')).toBeTruthy();

    await scrollTo(0);
    await waitFor(() => expect(main().getByText('Track 1')).toBeTruthy());
    expect(bridge.slices.map((slice) => slice.offset)).toEqual([0, 2450, 2500, 4950]);
  });

  it('does not ask again while scrolling within what it has', async () => {
    const { bridge } = await openPlaylist(5000);
    await waitFor(() => expect(row(1)).toBeTruthy());

    for (let scrolled = 0; scrolled <= 20 * ROW; scrolled += 40) await scrollTo(scrolled);

    expect(bridge.slices).toHaveLength(1);
  });

  it('holds the place of a row that is still on its way', async () => {
    const { bridge } = await openPlaylist(5000);
    await waitFor(() => expect(row(1)).toBeTruthy());
    bridge.beforeSlice = () => new Promise(() => {});

    await scrollTo(1000 * ROW);

    expect(inRow(1001).getByText('1,001')).toBeTruthy();
    expect(inRow(1001).getByText('Loading…')).toBeTruthy();
  });

  it('says so when a playlist is empty and asks for no rows', async () => {
    const { bridge } = await openPlaylist(0);

    expect(meta()).toBe('0 tracks');
    expect(main().getByRole('heading', { name: 'No songs here yet' })).toBeTruthy();
    expect(main().queryByRole('table')).toBeNull();
    expect(bridge.slices).toEqual([]);
  });

  it('says what went wrong when the rows cannot be loaded', async () => {
    const bridge = fakeBridge();
    bridge.failSlices = 'tracks unavailable';

    await openPlaylist(5000, bridge);

    expect((await screen.findByRole('alert')).textContent).toContain('tracks unavailable');
  });

  it('keeps its length and place while it reloads after a song is removed', async () => {
    const { bridge } = await openPlaylist(5000);
    await waitFor(() => expect(row(1)).toBeTruthy());
    await scrollTo(300 * ROW);
    await waitFor(() => expect(main().getByText('Track 301')).toBeTruthy());
    const slow = deferred<undefined>();
    bridge.beforeSlice = () => slow.promise;
    bridge.slices.length = 0;

    await fireEvent.click(
      main().getByRole('button', { name: 'Remove Track 301 from this playlist' }),
    );

    // The new length is still on its way: nothing collapses or goes to the top.
    await waitFor(() => expect(bridge.slices.length).toBeGreaterThan(0));
    expect(main().getByRole('table').getAttribute('aria-rowcount')).toBe('5001');
    expect(main().getAllByRole('rowgroup')[1].style.height).toBe(`${5000 * ROW}px`);
    expect(row(301)).toBeTruthy();
    expect(bridge.slices.map((slice) => slice.offset)).not.toContain(0);

    slow.resolve(undefined);

    // The old rows stay until the new ones come, then the new length shows.
    await waitFor(() =>
      expect(main().getByRole('table').getAttribute('aria-rowcount')).toBe('5000'),
    );
    await waitFor(() => {
      const updatedRow = rows().find((each) => each.getAttribute('aria-rowindex') === '302');
      expect(updatedRow && within(updatedRow).getByText('Track 302')).toBeTruthy();
    });
    expect(main().queryByText('Track 301')).toBeNull();
  });

  it('opens each playlist at its own top, with its own rows', async () => {
    const { bridge } = await openPlaylist(5000);
    await waitFor(() => expect(row(1)).toBeTruthy());

    bridge.lists.push({ id: 'p2', name: 'Tunnel mixes', entries: trackSlice(0, 2, 2).tracks });
    bridge.emitPlaylists({
      revision: 50,
      playlists: bridge.lists.map((list) => ({
        id: list.id,
        name: list.name,
        trackCount: list.entries.length,
        durationMs: 0,
        withoutLength: 0,
        coverTrack: null,
        importedFrom: null,
      })),
      changed: 'p2',
    });
    await fireEvent.click(await screen.findByRole('link', { name: 'Tunnel mixes, playlist' }));

    await waitFor(() => expect(bridge.slices.at(-1)?.id).toBe('p2'));
    expect(bridge.slices.at(-1)?.offset).toBe(0);
    await waitFor(() => expect(rows()).toHaveLength(2));
  });

  it('plays from the first song with the large button of its head', async () => {
    const { bridge } = await openPlaylist(2);
    const play = main().getByRole('button', { name: 'Play Night shift' });
    await waitFor(() => expect(play.getAttribute('aria-disabled')).toBe('false'));

    await fireEvent.click(play);

    const first = bridge.lists[0].entries[0].id;
    expect(bridge.commands).toEqual([['playList', { kind: 'playlist', id: 'night-shift' }, 0, first]]);
  });

  it('turns shuffle on from its head and shows what Rust says', async () => {
    const { bridge } = await openPlaylist(2);
    const shuffle = () => main().getByRole('button', { name: 'Shuffle' });

    await fireEvent.click(shuffle());
    expect(bridge.commands).toEqual([['toggleShuffle']]);
    expect(shuffle().getAttribute('aria-pressed')).toBe('false');

    bridge.emitPlayer(playerState({ revision: 5, shuffle: true }));
    await waitFor(() => expect(shuffle().getAttribute('aria-pressed')).toBe('true'));
  });

  it('marks the row of the current song, moving while it plays', async () => {
    const { bridge } = await openPlaylist(2);
    await waitFor(() => expect(rows()).toHaveLength(2));
    const track = bridge.lists[0].entries[1];
    const now = { key: 1, track, autoplay: false, alone: false };

    bridge.emitPlayer(playerState({ revision: 5, status: 'playing', current: now }));

    await waitFor(() => expect(row(2)?.getAttribute('aria-current')).toBe('true'));
    expect(inRow(2).getByRole('img', { name: 'Playing' })).toBeTruthy();
    expect(row(1)?.getAttribute('aria-current')).toBeNull();

    bridge.emitPlayer(playerState({ revision: 6, status: 'paused', current: now }));
    await waitFor(() => expect(inRow(2).getByRole('img', { name: 'Paused' })).toBeTruthy());
  });

  it('likes a song from its row', async () => {
    const { bridge } = await openPlaylist(2);

    await fireEvent.click(await main().findByRole('button', { name: 'Like Track 1' }));

    expect(bridge.commands).toEqual([['likeTrack', bridge.lists[0].entries[0].id]]);
    await waitFor(() =>
      expect(main().getByRole('button', { name: 'Like Track 1' }).getAttribute('aria-pressed')).toBe(
        'true',
      ),
    );
  });

  it('says when each song was added, where that is known', async () => {
    const bridge = fakeBridge();
    const [first, second] = trackSlice(0, 2, 2).tracks;
    bridge.lists[0].entries = [{ ...first, addedAt: Date.UTC(2026, 9, 14, 12) }, second];
    render(App, { props: appStores(bridge) });
    await fireEvent.click(await screen.findByRole('link', { name: /^night shift, playlist$/i }));

    expect(await main().findByText('Oct 14, 2026')).toBeTruthy();
  });

  it('has no date column for an imported playlist', async () => {
    const bridge = fakeBridge();
    bridge.lists[0].importedFrom = 'spotify';
    await openPlaylist(2, bridge);
    await waitFor(() => expect(rows()).toHaveLength(2));

    expect(main().queryByRole('columnheader', { name: 'Date added' })).toBeNull();
  });
});
