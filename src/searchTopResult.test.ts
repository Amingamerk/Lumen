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

const rowsOf = (name: string) => [
  ...main().getByRole('region', { name }).querySelectorAll<HTMLElement>('li.track'),
];

/** The names of a row's buttons in order, with the song's title taken out. */
const actions = (row: Element, title: string) =>
  [...row.querySelectorAll('.track-end button')].map((button) =>
    button.getAttribute('aria-label')?.replace(title, '…'),
  );

function fits(element: Element, selector: string): boolean {
  try {
    return element.matches(selector);
  } catch {
    return false;
  }
}

/**
 * What app.css says for this element in a list this wide: the last rule that fits wins.
 * A stand-in for layout only: it ignores specificity and takes `min-width` blocks at every width.
 */
function declared(element: Element, property: string, listWidth: number): string {
  const css = appCss
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(
      /@container \(max-width: (\d+)px\) \{((?:[^{}]|\{[^{}]*\})*)\}/g,
      (_, max: string, body: string) => (listWidth <= Number(max) ? body : ''),
    );
  let value = '';
  for (const [, selector, body] of css.matchAll(/([^{};]+)\{([^{}]*)\}/g)) {
    const found = body.match(new RegExp(`(?:^|;)\\s*${property}:\\s*([^;]+)`));
    if (found && fits(element, selector.trim())) value = found[1].trim();
  }
  return value;
}

/** The row's cells and grid columns in a list this wide, and what is left for the title. */
function layout(row: Element, listWidth: number) {
  const px = (element: Element, property: string) =>
    parseFloat(declared(element, property, listWidth));
  const columns = declared(row, 'grid-template-columns', listWidth)
    .replace(/minmax\([^)]*\)/, 'title')
    .split(/\s+/);
  const shown = cells(row).filter((cell) => declared(cell, 'display', listWidth) !== 'none');
  const end = row.querySelector('.track-end') as Element;
  const buttons = [...end.querySelectorAll('button')];
  const actionsWidth =
    buttons.reduce((sum, button) => sum + px(button, 'width'), 0) +
    px(end, 'gap') * (buttons.length - 1);
  const fixed = columns.reduce((sum, column) => sum + (parseFloat(column) || 0), 0);
  return {
    columns: columns.length,
    cells: shown.length,
    title: listWidth - fixed - actionsWidth - px(row, 'column-gap') * (columns.length - 1),
  };
}

describe('Top result quick-play rows', () => {
  it('have the actions of a Songs row, in the same order and under the same names', async () => {
    await openSearch(artistTop, [harbor, lamp], [third, fourth]);

    const [quick] = rowsOf('Top result');
    const [listed] = rowsOf('Songs');

    expect(actions(quick, harbor.title)).toEqual([
      'Like …',
      'Queue … to play next',
      'Add … to the queue',
      'Start radio from …',
      'Add … to a playlist',
    ]);
    expect(actions(quick, harbor.title)).toEqual(actions(listed, third.title));
  });

  it('like, queue and add the song of their own row', async () => {
    const bridge = await openSearch(artistTop, [harbor, lamp], [third, fourth]);
    const row = within(rowsOf('Top result')[1]);

    await fireEvent.click(row.getByRole('button', { name: `Like ${lamp.title}` }));
    await fireEvent.click(row.getByRole('button', { name: `Queue ${lamp.title} to play next` }));
    await fireEvent.click(row.getByRole('button', { name: `Add ${lamp.title} to a playlist` }));

    expect(bridge.likedIds).toEqual([lamp.id]);
    expect(bridge.commands).toContainEqual(['queueTrack', lamp.id, 'next']);
    expect(screen.getByRole('dialog').textContent).toContain(lamp.title);
  });

  it('lay out cover, title, source and actions in one line, like the Songs rows', async () => {
    await openSearch(artistTop, [harbor, lamp], [third, fourth]);

    const [quick] = rowsOf('Top result');
    const [listed] = rowsOf('Songs');
    const shape = (row: Element) => cells(row).map((cell) => cell.className);
    expect(shape(quick)).toEqual(shape(listed));
    // No utility class on the badges: it would beat the rule that hides them.
    expect(shape(quick).slice(2)).toEqual(['track-sources', 'track-end']);
  });

  it('leave the title readable at every list width', async () => {
    await openSearch(artistTop, [harbor, lamp], [third, fourth]);
    const [quick] = rowsOf('Top result');

    // 380px is the narrowest the main view leaves a list.
    for (const width of [380, 420, 503, 504, 640, 1000]) {
      const { columns, cells: shown, title } = layout(quick, width);
      // One column for every cell, or the actions wrap under the cover.
      expect([width, columns]).toEqual([width, shown]);
      expect(title, `title in a ${width}px list`).toBeGreaterThanOrEqual(160);
    }
  });

  it('stand beside the card only where they keep the full row of the Songs list', async () => {
    await openSearch(artistTop, [harbor, lamp], [third, fourth]);
    const [quick] = rowsOf('Top result');

    const grid = quick.closest('.grid') as Element;
    const beside = grid.className.match(
      /@min-\[(\d+)rem\]:grid-cols-\[minmax\(0,2fr\)_minmax\(0,3fr\)\]/,
    );
    // At that width the rows get three fifths of what the 24px gap leaves.
    const column = ((Number(beside?.[1]) * 16 - 24) * 3) / 5;

    expect(layout(quick, column).cells).toBe(4);
    expect(layout(quick, column).title).toBeGreaterThanOrEqual(160);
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

  it("opens the card's context menu from the keyboard", async () => {
    await openSongTop();

    const card = section('Top result').getByRole('button', { name: playName(harbor) });
    await fireEvent.keyDown(card, { key: 'F10', shiftKey: true });

    expect(screen.getByRole('menu', { name: harbor.title })).toBeTruthy();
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
