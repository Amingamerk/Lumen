// The Top Result card and its quick-play rows under the All type chip.
import { readFileSync } from 'node:fs';
import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { HitRow, TrackRow } from './lib/ipc';
import { appStores, fakeBridge, searchView, showSearch, tracks } from './lib/testing';

const appCss = readFileSync('src/app.css', 'utf8');

const song = (id: string, title: string): TrackRow => ({ ...tracks()[0], id, title });
const [harbor, lamp] = tracks();
const [third, fourth, fifth] = [
  song('t3', 'Third Song'),
  song('t4', 'Fourth Song'),
  song('t5', 'Fifth Song'),
];

const artistTop: HitRow = {
  id: 'r1',
  kind: 'artist',
  title: 'Ada Brook',
  by: [],
  detail: null,
  hasArt: true,
  openable: false,
};
/** As Rust sends a top result that is a song: it cannot be opened. */
const songTop: HitRow = {
  id: harbor.id,
  kind: 'song',
  title: harbor.title,
  by: harbor.artists,
  detail: harbor.album,
  hasArt: true,
  openable: false,
};

async function openSearch(best: HitRow, quick: TrackRow[], list: TrackRow[]) {
  const bridge = fakeBridge();
  bridge.accountStatus = 'connected';
  bridge.answer = (query, filter, kind) =>
    searchView(query, filter, { kind, top: { best, songs: quick }, tracks: list });
  bridge.remembered = { query: 'harbor', filter: 'all', kind: 'all' };
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  await showSearch();
  await screen.findByRole('region', { name: 'Top result' });
  return bridge;
}

/** As Rust sends it: the song first on its own card, and in the Songs list too. */
const openSongTop = () =>
  openSearch(songTop, [harbor, lamp, third], [harbor, fourth, lamp, fifth]);

const main = () => within(screen.getByRole('main'));
const section = (name: string) => within(main().getByRole('region', { name }));
const playName = (row: TrackRow) => `Play ${row.title} by ${row.artists.join(', ')}`;
const plays = (name: string) =>
  section(name)
    .getAllByRole('button', { name: /^Play / })
    .map((button) => button.getAttribute('aria-label'));

/** What a song row lays out in its grid. The play button lies over the row. */
const cells = (row: Element) =>
  [...(row.firstElementChild?.children ?? [])].filter(
    (child) => !child.classList.contains('row-play'),
  );

/** How many columns app.css gives this row: the last rule that fits it wins. */
function columns(row: Element): number {
  const rules = [...appCss.matchAll(/([^{};/]+)\{[^{}]*?grid-template-columns:\s*([^;]+);/g)];
  const fitting = rules.filter(([, selector]) => {
    const name = selector.trim();
    return /\.track(?![\w-])/.test(name) && row.matches(name);
  });
  const template = fitting.at(-1)?.[2] ?? '';
  return template.replace(/\([^)]*\)/g, '').trim().split(/\s+/).length;
}

describe('Top result quick-play rows', () => {
  it('lay out cover, title, source and actions in one line, like the Songs rows', async () => {
    await openSearch(artistTop, [harbor, lamp], [third, fourth]);

    const rowsOf = (name: string) => [
      ...main().getByRole('region', { name }).querySelectorAll('li.track'),
    ];
    const [quick] = rowsOf('Top result');
    const [listed] = rowsOf('Songs');
    const shape = (row: Element) => cells(row).map((cell) => cell.className);
    expect(shape(quick)).toEqual(shape(listed));
    expect(cells(quick).at(-1)?.className).toBe('track-end');

    // One column for every cell, or the actions wrap under the cover.
    for (const row of [...rowsOf('Top result'), ...rowsOf('Songs')]) {
      expect(columns(row)).toBe(cells(row).length);
    }

    const radio = within(quick as HTMLElement).getByRole('button', {
      name: `Start radio from ${harbor.title}`,
    });
    expect(radio.parentElement?.className).toBe('track-end');
  });
});

describe('A top result that is a song', () => {
  it('appears once, with the next best songs in the quick-play rows', async () => {
    await openSongTop();

    expect(main().getAllByRole('button', { name: playName(harbor) })).toHaveLength(1);
    expect(main().getAllByText(harbor.title)).toHaveLength(1);
    // The card's own button, then the rows: the rest of the card's songs, filled from the list.
    expect(plays('Top result')).toEqual([harbor, lamp, third, fourth].map(playName));
    expect(plays('Songs')).toEqual([fourth, lamp, fifth].map(playName));
  });

  it('plays from the card', async () => {
    const bridge = await openSongTop();

    await fireEvent.click(section('Top result').getByRole('button', { name: playName(harbor) }));

    expect(bridge.commands).toEqual([['playSearchResult', harbor.id]]);
  });

  it('plays and queues the song of the row that was pressed', async () => {
    const bridge = await openSongTop();

    await fireEvent.click(section('Top result').getByRole('button', { name: playName(lamp) }));
    await fireEvent.click(section('Songs').getByRole('button', { name: playName(fifth) }));
    await fireEvent.click(
      section('Songs').getByRole('button', { name: `Queue ${fourth.title} to play next` }),
    );
    await fireEvent.click(
      section('Songs').getByRole('button', { name: `Add ${lamp.title} to the queue` }),
    );

    expect(bridge.commands).toEqual([
      ['playSearchResult', lamp.id],
      ['playSearchResult', fifth.id],
      ['queueTrack', fourth.id, 'next'],
      ['queueTrack', lamp.id, 'last'],
    ]);
  });

  it("keeps the song's other actions in the card's context menu", async () => {
    const bridge = await openSongTop();

    const card = section('Top result').getByRole('button', { name: playName(harbor) });
    await fireEvent.contextMenu(card);

    const menu = within(screen.getByRole('menu', { name: harbor.title }));
    expect(menu.getAllByRole('menuitem').map((item) => item.textContent?.trim())).toEqual([
      'Play next',
      'Add to queue',
      `Start radio from ${harbor.title}`,
      'Add to playlist',
      'Like',
    ]);

    await fireEvent.click(menu.getByRole('menuitem', { name: 'Play next' }));

    expect(bridge.commands).toEqual([['queueTrack', harbor.id, 'next']]);
  });

  it('stands alone when it is the only song found', async () => {
    const bridge = await openSearch(songTop, [harbor], [harbor]);

    expect(main().queryByRole('region', { name: 'Songs' })).toBeNull();
    expect(section('Top result').queryByRole('list')).toBeNull();
    expect(plays('Top result')).toEqual([playName(harbor)]);

    await fireEvent.click(section('Top result').getByRole('button', { name: playName(harbor) }));

    expect(bridge.commands).toEqual([['playSearchResult', harbor.id]]);
  });
});
