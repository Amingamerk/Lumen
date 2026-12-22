// Spotify songs on the Search view, driven through the whole app against the
// fake Rust side.
import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import type { SearchView, SourceFilter, TrackRow } from './lib/ipc';
import {
  appStores,
  fakeBridge,
  playerState,
  queueSlice,
  searchView,
  spotifyPlayback,
  tracks,
  showSearch,
} from './lib/testing';

const main = () => within(screen.getByRole('main'));
const songs = () => within(main().getByRole('region', { name: 'Songs' }));
const bar = () => within(screen.getByRole('region', { name: 'Player' }));
const text = () => screen.getByRole('main').textContent?.replace(/\s+/g, ' ') ?? '';
const heading = (name: string) => main().findByRole('heading', { name });

const spot = (title: string): TrackRow => ({
  ...tracks()[0],
  id: title,
  title,
  artists: ['Ada Brook'],
  sources: [{ source: 'spotify', badge: 'SP' }],
  unmatched: true,
});

async function openSearch(
  filter: SourceFilter,
  view: Partial<SearchView>,
  prepare: (bridge: ReturnType<typeof fakeBridge>) => void = () => {},
) {
  const bridge = fakeBridge();
  bridge.accountStatus = 'connected';
  bridge.spotifyPlayback = spotifyPlayback({ connected: true });
  bridge.remembered = { query: 'rain', filter, kind: 'all' };
  bridge.answer = (query, chosen, kind) => searchView(query, chosen, { kind, ...view });
  prepare(bridge);
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  await showSearch();
  await within(screen.getByRole('banner')).findByRole('searchbox');
  return bridge;
}

const nothing = (status: SearchView['status']): Partial<SearchView> => ({
  status,
  youtube: 'idle',
  spotify: status,
  tracks: [],
});

const only = (tracks: TrackRow[]): Partial<SearchView> => ({
  youtube: 'idle',
  spotify: 'results',
  tracks,
});

describe('Spotify search', () => {
  it('has a source chip of its own that asks Rust for Spotify', async () => {
    const bridge = await openSearch('all', {});

    await fireEvent.click(await main().findByRole('radio', { name: 'Spotify' }));

    expect(bridge.filterChanges).toEqual(['spotify']);
  });

  it('lists its songs under its chip, without type chips and without radio', async () => {
    const bridge = await openSearch('spotify', only([spot('Rain')]));

    await main().findByRole('region', { name: 'Songs' });

    expect(main().queryByRole('group', { name: 'Type' })).toBeNull();
    expect(songs().getByText('SP')).toBeTruthy();
    expect(songs().queryByRole('button', { name: /^Start radio/ })).toBeNull();
    expect(songs().getByRole('button', { name: 'Add Rain to a playlist' })).toBeTruthy();
    expect(songs().getByRole('button', { name: 'Queue Rain to play next' })).toBeTruthy();

    await fireEvent.click(songs().getByRole('button', { name: 'Play Rain by Ada Brook' }));

    expect(bridge.commands).toEqual([['playSearchResult', 'Rain']]);
  });

  it('shows one row of three sources and plays it from the one chosen', async () => {
    const merged: TrackRow = {
      ...tracks()[0],
      id: 'Rain',
      title: 'Rain',
      artists: ['Ada Brook'],
      sources: [
        { source: 'youtube', badge: 'YT' },
        { source: 'soundcloud', badge: 'SC', unplayable: true },
        { source: 'spotify', badge: 'SP' },
      ],
    };
    const bridge = await openSearch('all', { spotify: 'results', tracks: [merged] });

    await main().findByRole('region', { name: 'Songs' });
    for (const badge of ['YT', 'SC', 'SP']) expect(songs().getByText(badge)).toBeTruthy();
    expect(songs().getByTitle('SoundCloud, cannot be played')).toBeTruthy();
    const play = songs().getByRole('button', { name: 'Play Rain by Ada Brook' });
    await fireEvent.click(play);
    await fireEvent.contextMenu(play);

    const offered = screen.getAllByRole('menuitem', { name: /^Play on/ });
    // The service that will not play it is not offered.
    expect(offered.map((item) => item.textContent?.replace(/\s+/g, ' ').trim())).toEqual([
      'Play on YouTube Music',
      'Play on Spotify',
    ]);
    await fireEvent.click(offered[1]);

    expect(bridge.commands).toEqual([
      ['playSearchResult', 'Rain'],
      ['playSearchResult', 'Rain', 'spotify'],
    ]);
  });

  it('keeps radio for an unmatched song in the player bar and the queue', async () => {
    const bridge = await openSearch('spotify', only([spot('Rain')]), (bridge) => {
      bridge.answerQueue = (offset, limit) => {
        const slice = queueSlice(offset, limit, 1);
        return { ...slice, items: slice.items.map((item) => ({ ...item, track: spot('Mist') })) };
      };
    });
    const current = { key: 1, track: spot('Rain'), autoplay: false, alone: false };

    bridge.emitPlayer(playerState({ current, upcoming: 1 }));
    bridge.emit({ route: { view: 'search' }, queueOpen: true, canGoBack: false, canGoForward: false, entry: 0, revision: 9 });

    expect(await bar().findByRole('button', { name: 'Start radio from Rain' })).toBeTruthy();
    const panel = within(await screen.findByRole('complementary', { name: 'Queue' }));
    expect(await panel.findByRole('button', { name: 'Start radio from Mist' })).toBeTruthy();
  });

  it('says under its chip that repeated errors paused search, not playback', async () => {
    await openSearch('spotify', nothing('paused'));

    expect(await heading('Spotify search is paused')).toBeTruthy();
    expect(text()).toContain('unexpected answer three times');
    expect(text()).toContain('Songs still play. Restart Lumen to search again.');
    // There is nothing to try again before that.
    expect(main().queryByRole('button', { name: 'Try again' })).toBeNull();
  });

  it('says under its chip that Spotify changed and Lumen needs an update', async () => {
    await openSearch('spotify', nothing('changed'));

    expect(
      await heading('Spotify changed how its web player works; Lumen needs an update'),
    ).toBeTruthy();
    // Only an update helps.
    expect(main().queryByRole('button', { name: 'Try again' })).toBeNull();
  });

  it('asks to connect the playback account under its chip', async () => {
    const bridge = await openSearch('spotify', nothing('idle'), (bridge) => {
      bridge.spotifyPlayback = spotifyPlayback();
    });
    expect(await heading('Connect Spotify playback to search it')).toBeTruthy();
    expect(text()).toContain('separate free Spotify account, never your main one');

    await fireEvent.click(main().getByRole('button', { name: 'Connect' }));
    const go = screen.getByRole('button', { name: 'Continue to Spotify' }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    await fireEvent.click(screen.getByRole('checkbox'));
    await fireEvent.click(go);

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([['connectSpotifyPlayback']]);
  });

  it('connects nothing when the notice is escaped', async () => {
    const bridge = await openSearch('spotify', nothing('idle'), (bridge) => {
      bridge.spotifyPlayback = spotifyPlayback();
    });

    await fireEvent.click(await main().findByRole('button', { name: 'Connect' }));
    await fireEvent.keyDown(document.body, { key: 'Escape' });

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it.each([
    [{ kind: 'login' }, 'Log in again to search Spotify.'],
    [{ kind: 'history' }, 'cannot keep its pacing history'],
    [{ kind: 'until', untilMs: 1_700_000_000_000 }, 'It starts again at'],
  ] as const)('says that search is paused: %o', async (paused, why) => {
    await openSearch('spotify', nothing('blocked'), (bridge) => {
      bridge.spotifyPlayback = spotifyPlayback({ connected: true, paused });
    });

    expect(await heading('Spotify search is paused')).toBeTruthy();
    expect(text()).toContain(why);
  });

  it('opens the playback-account login when Spotify search is paused for a login', async () => {
    const bridge = await openSearch('spotify', nothing('blocked'), (bridge) => {
      bridge.spotifyPlayback = spotifyPlayback({ connected: true, paused: { kind: 'login' } });
    });

    expect(await heading('Spotify search is paused')).toBeTruthy();
    expect(text()).toContain('Log in again to search Spotify.');
    await fireEvent.click(main().getByRole('button', { name: 'Log in again' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([['connectSpotifyPlayback']]);
  });

  it.each([
    ['loading', 'Searching Spotify…'],
    ['offline', 'Could not reach Spotify'],
    ['unexpected', 'Spotify gave an unexpected answer'],
    ['noResults', 'No matches for “rain”'],
  ] as const)('explains %s under its chip', async (status, title) => {
    await openSearch('spotify', nothing(status), (bridge) => {
      bridge.accountStatus = 'disconnected';
    });

    expect(await heading(title)).toBeTruthy();
  });

  it('says that three unexpected answers pause it', async () => {
    await openSearch('spotify', nothing('unexpected'));

    await heading('Spotify gave an unexpected answer');

    expect(text()).toContain('Three of these pause Spotify search.');
  });

  it('keeps its results on the All chip while YouTube Music is signed out', async () => {
    await openSearch(
      'all',
      { youtube: 'blocked', spotify: 'results', tracks: [spot('Rain')] },
      (bridge) => {
        bridge.accountStatus = 'disconnected';
      },
    );

    await main().findByRole('region', { name: 'Songs' });

    expect(main().queryByRole('heading', { name: 'Sign in to search YouTube Music' })).toBeNull();
  });

  it('shows the empty result from Spotify when YouTube Music is signed out', async () => {
    await openSearch(
      'all',
      { youtube: 'blocked', spotify: 'noResults', status: 'noResults', tracks: [] },
      (bridge) => {
        bridge.accountStatus = 'disconnected';
      },
    );

    expect(await heading('No matches for “rain”')).toBeTruthy();
    expect(main().queryByRole('heading', { name: 'Sign in to search YouTube Music' })).toBeNull();
  });

  it.each([
    ['offline', 'Could not reach Spotify.'],
    ['blocked', 'Spotify is not searched right now.'],
    ['paused', 'Spotify search is paused after repeated errors. Restart Lumen to search again.'],
    ['loading', 'Searching Spotify…'],
  ] as const)('keeps the other results when Spotify is %s', async (spotify, note) => {
    await openSearch('all', { spotify });

    await main().findByRole('region', { name: 'Songs' });

    expect(text()).toContain(note);
  });

  it('says nothing about a playback account that is not connected', async () => {
    await openSearch('all', { spotify: 'blocked' }, (bridge) => {
      bridge.spotifyPlayback = spotifyPlayback();
    });

    await main().findByRole('region', { name: 'Songs' });

    expect(text()).not.toContain('Spotify is not searched');
  });
});
