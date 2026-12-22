// The Discover page, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from './lib/testing/app';
import { appStores, fakeBridge, tracks } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const region = (name: string) => screen.findByRole('region', { name });

/** A fake with something in every section. */
function listener() {
  const bridge = fakeBridge();
  const [first, second] = tracks();
  bridge.discover = {
    source: null,
    recentSeeds: [first, second],
    because: [
      { seed: 'First seed', tracks: [first] },
      { seed: 'Second seed', tracks: [second] },
    ],
    forYou: [second],
    playlists: [
      {
        id: 'night-shift',
        name: 'Night shift',
        trackCount: 2,
        durationMs: 0,
        withoutLength: 0,
        coverTrack: null,
        importedFrom: null,
      },
    ],
    rediscover: [first],
  };
  return { bridge, first, second };
}

async function openDiscover(bridge = fakeBridge()) {
  render(App, { props: appStores(bridge) });
  await fireEvent.click(await sidebar().findByRole('link', { name: 'Discover' }));
  await waitFor(() =>
    expect(main().getByRole('heading', { level: 1 }).textContent).toBe('Discover'),
  );
  return bridge;
}

const chip = (name: string) =>
  within(main().getByRole('group', { name: 'Source' })).getByRole<HTMLInputElement>('radio', {
    name,
  });

describe('Discover', () => {
  it('sits between Home and Library in the sidebar', async () => {
    render(App, { props: appStores(fakeBridge()) });
    await sidebar().findByRole('link', { name: 'Discover' });

    const links = sidebar()
      .getAllByRole('link')
      .map((link) => link.textContent?.trim())
      .filter((name) => ['Home', 'Discover', 'Library'].includes(name ?? ''));

    expect(links).toEqual(['Home', 'Discover', 'Library']);
  });

  it('shows every section Rust answers', async () => {
    const { bridge } = listener();
    await openDiscover(bridge);

    for (const name of [
      'Start a mix from what you played',
      'Because you played First seed',
      'Because you played Second seed',
      'Picked from your likes',
      'Playlists for you',
      'Rediscover',
    ]) {
      expect(await region(name)).toBeTruthy();
    }
    expect(bridge.discoverSources).toEqual([null]);
  });

  it('starts a radio from a recently played song, without playing the row', async () => {
    const { bridge, first } = listener();
    await openDiscover(bridge);
    const seeds = within(await region('Start a mix from what you played'));

    await fireEvent.click(
      seeds.getByRole('button', { name: new RegExp(`^Start a mix from ${first.title},`) }),
    );

    expect(bridge.commands).toEqual([['startRadio', first.id]]);
  });

  it('plays a picked song from its row as shown', async () => {
    const { bridge, second } = listener();
    await openDiscover(bridge);
    const picks = within(await region('Picked from your likes'));

    await fireEvent.click(picks.getByRole('button', { name: new RegExp(`^Play ${second.title}`) }));

    expect(bridge.commands).toEqual([
      ['playList', { kind: 'row', ids: [second.id] }, 0, second.id],
    ]);
  });

  it('plays a "Because you played" song from its row', async () => {
    const { bridge, first } = listener();
    await openDiscover(bridge);
    const row = within(await region('Because you played First seed'));

    await fireEvent.click(row.getByRole('button', { name: new RegExp(`^Play ${first.title}`) }));

    expect(bridge.commands).toEqual([
      ['playList', { kind: 'row', ids: [first.id] }, 0, first.id],
    ]);
    expect(row.getByRole('button', { name: /Play all/ })).toBeTruthy();
  });

  it('labels a seed tile without artists by its title alone', async () => {
    const { bridge, first } = listener();
    bridge.discover.recentSeeds = [{ ...first, artists: [] }];
    await openDiscover(bridge);
    const seeds = within(await region('Start a mix from what you played'));

    await fireEvent.click(seeds.getByRole('button', { name: `Start a mix from ${first.title}` }));

    expect(bridge.commands).toEqual([['startRadio', first.id]]);
  });

  it('asks Rust again for the chosen source', async () => {
    const { bridge } = listener();
    await openDiscover(bridge);
    await region('Rediscover');

    await fireEvent.click(chip('SoundCloud'));

    await waitFor(() => expect(bridge.discoverSources).toEqual([null, 'soundcloud']));
  });

  it('says so when the library has nothing for it', async () => {
    await openDiscover();

    expect(await main().findByText('Nothing to discover yet')).toBeTruthy();
    expect(main().queryByRole('group', { name: 'Source' })).toBeNull();
  });

  it('says so when a source has nothing, and keeps the chips', async () => {
    const { bridge } = listener();
    bridge.discover.because = [];
    await openDiscover(bridge);
    await region('Rediscover');
    for (const part of ['recentSeeds', 'forYou', 'playlists', 'rediscover'] as const) {
      bridge.discover[part] = [];
    }

    await fireEvent.click(chip('Spotify'));

    expect(await main().findByText('Nothing from Spotify here yet.')).toBeTruthy();
    expect(chip('All')).toBeTruthy();
  });
});

describe('Discover while it is asked for', () => {
  it('keeps the last page on a new visit', async () => {
    const { bridge } = listener();
    await openDiscover(bridge);
    await region('Rediscover');
    await fireEvent.click(sidebar().getByRole('link', { name: 'Home' }));
    const ask = vi.spyOn(bridge, 'getDiscover').mockReturnValue(new Promise(() => {}));

    await fireEvent.click(sidebar().getByRole('link', { name: 'Discover' }));

    await waitFor(() => expect(ask).toHaveBeenCalled());
    expect(main().getByRole('region', { name: 'Rediscover' })).toBeTruthy();
    expect(chip('All').checked).toBe(true);
  });

  it('reserves the chip row above the heading', async () => {
    const bridge = fakeBridge();
    vi.spyOn(bridge, 'getDiscover').mockReturnValue(new Promise(() => {}));

    await openDiscover(bridge);

    const heading = main().getByRole('heading', { level: 1 });
    expect(heading.previousElementSibling?.matches('.home-chips')).toBe(true);
    expect(main().queryByRole('group', { name: 'Source' })).toBeNull();
  });
});

describe('Discover layout', () => {
  it('lists "Because you played" and "Picked from your likes" as artwork card shelves', async () => {
    const { bridge, first, second } = listener();
    await openDiscover(bridge);

    for (const [name, title] of [
      ['Because you played First seed', first.title],
      ['Picked from your likes', second.title],
    ] as const) {
      const shelf = await region(name);
      expect(shelf.querySelector('.shelf-row[data-layout="cards"] .card')).toBeTruthy();
      expect(shelf.querySelector('[data-layout="songs"]')).toBeNull();
      expect(within(shelf).getByRole('button', { name: /Play all/ })).toBeTruthy();
      expect(within(shelf).getByRole('button', { name: new RegExp(`^Play ${title}`) })).toBeTruthy();
    }
  });

  it('plays all of a picked shelf from its header', async () => {
    const { bridge, second } = listener();
    await openDiscover(bridge);
    const picks = within(await region('Picked from your likes'));

    await fireEvent.click(picks.getByRole('button', { name: /Play all/ }));

    expect(bridge.commands).toEqual([['playList', { kind: 'row', ids: [second.id] }, 0, second.id]]);
  });

  it('draws mix tiles as large cover cards', async () => {
    const { bridge } = listener();
    await openDiscover(bridge);
    const seeds = await region('Start a mix from what you played');

    expect(seeds.querySelectorAll('.seed-tile .seed-art')).toHaveLength(2);
  });

  it('opens a track context menu on right-click with queue, radio, and like actions', async () => {
    const { bridge, second } = listener();
    await openDiscover(bridge);
    const picks = within(await region('Picked from your likes'));
    const card = picks
      .getByRole('button', { name: new RegExp(`^Play ${second.title}`) })
      .closest('.card');
    if (!card) throw new Error('expected TrackCard element');

    await fireEvent.contextMenu(card);
    const menu = await screen.findByRole('menu');
    expect(within(menu).getByRole('menuitem', { name: 'Play next' })).toBeTruthy();
    expect(within(menu).getByRole('menuitem', { name: 'Add to queue' })).toBeTruthy();
    expect(
      within(menu).getByRole('menuitem', { name: `Start radio from ${second.title}` }),
    ).toBeTruthy();
    expect(within(menu).getByRole('menuitem', { name: 'Like' })).toBeTruthy();

    await fireEvent.click(within(menu).getByRole('menuitem', { name: 'Play next' }));
    await waitFor(() =>
      expect(bridge.commands).toContainEqual(['queueTrack', second.id, 'next']),
    );
  });
});
