// The Top Result card and its quick-play rows under the All type chip.
import { readFileSync } from 'node:fs';
import { render, screen, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { HitRow, TrackRow } from './lib/ipc';
import { appStores, fakeBridge, searchView, showSearch, tracks } from './lib/testing';

const appCss = readFileSync('src/app.css', 'utf8');

const song = (id: string, title: string): TrackRow => ({ ...tracks()[0], id, title });
const [harbor, lamp] = tracks();
const [third, fourth] = [song('t3', 'Third Song'), song('t4', 'Fourth Song')];

const artistTop: HitRow = {
  id: 'r1',
  kind: 'artist',
  title: 'Ada Brook',
  by: [],
  detail: null,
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
}

const main = () => within(screen.getByRole('main'));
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
