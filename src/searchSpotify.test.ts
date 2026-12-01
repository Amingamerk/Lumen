// Spotify songs on the Search view, driven through the whole app against the
// fake Rust side.
import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { SearchView, SourceFilter, TrackRow } from './lib/ipc';
import {
  appStores,
  fakeBridge,
  playerState,
  searchView,
  spotifyPlayback,
  tracks,
} from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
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
  await fireEvent.click(sidebar().getByRole('link', { name: 'Search' }));
  await main().findByRole('searchbox');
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

    await fireEvent.click(main().getByRole('radio', { name: 'Spotify' }));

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

  it('offers no radio from the player bar either', async () => {
    const bridge = await openSearch('spotify', only([spot('Rain')]));
    const current = { key: 1, track: spot('Rain'), autoplay: false, alone: false };

    bridge.emitPlayer(playerState({ current }));

    await bar().findByText('Rain');
    expect(bar().queryByRole('button', { name: /^Start radio/ })).toBeNull();
  });

  it('asks to connect the playback account under its chip', async () => {
    const bridge = await openSearch('spotify', nothing('idle'), (bridge) => {
      bridge.spotifyPlayback = spotifyPlayback();
    });
    expect(await heading('Connect Spotify playback to search it')).toBeTruthy();
    expect(text()).toContain('separate free Spotify account, never your main one');

    await fireEvent.click(main().getByRole('button', { name: 'Connect' }));

    expect(bridge.commands).toEqual([['connectSpotifyPlayback']]);
  });

  it.each([
    [{ kind: 'login' }, 'Disconnect and connect again'],
    [{ kind: 'history' }, 'cannot keep its pacing history'],
    [{ kind: 'until', untilMs: 1_700_000_000_000 }, 'It starts again at'],
  ] as const)('says that search is paused: %o', async (paused, why) => {
    await openSearch('spotify', nothing('blocked'), (bridge) => {
      bridge.spotifyPlayback = spotifyPlayback({ connected: true, paused });
    });

    expect(await heading('Spotify search is paused')).toBeTruthy();
    expect(text()).toContain(why);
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
    // YouTube Music's three strikes are not Spotify's.
    expect(text()).not.toContain('Three in a row');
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

  it.each([
    ['offline', 'Could not reach Spotify.'],
    ['blocked', 'Spotify is not searched right now.'],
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
