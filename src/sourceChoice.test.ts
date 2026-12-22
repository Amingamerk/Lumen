// Choosing which service a song plays from: the badges on a row and the pills in
// the player bar, through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import type { SourceKind, TrackRow } from './lib/ipc';
import { SOURCE_BADGES } from './lib/sources';
import {
  appStores,
  fakeBridge,
  playerState,
  spotifyImport,
  spotifyPlayback,
  tracks,
} from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const bar = () => within(screen.getByRole('region', { name: 'Player' }));

const song = (...sources: SourceKind[]): TrackRow => ({
  ...tracks()[0],
  sources: sources.map((source) => ({ source, badge: SOURCE_BADGES[source] })),
});

async function openApp(bridge = fakeBridge()) {
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: /^night shift, playlist$/i });
  await waitFor(() => expect(bridge.calls).toContain('getPlayerState'));
  await waitFor(() => expect(bridge.calls).toContain('getSpotifyPlayback'));
  return bridge;
}

const connect = (bridge: ReturnType<typeof fakeBridge>) =>
  bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 2, connected: true }));

describe('the sources in the player bar', () => {
  const named = () => bar().queryByText(/^From /)?.textContent?.replace(/\s+/g, ' ').trim();
  const pill = (name: RegExp) => bar().queryByRole('button', { name });
  const pressed = (name: RegExp) => pill(name)?.getAttribute('aria-pressed');

  async function playing(track: TrackRow, service: SourceKind) {
    const bridge = await openApp();
    bridge.emitPlayer(
      playerState({ current: { key: 1, track, autoplay: false, alone: false }, service }),
    );
    await bar().findByText(track.title);
    return bridge;
  }

  it('offers Spotify beside the match only while the playback account is connected', async () => {
    const bridge = await playing(song('spotify', 'youtube'), 'youtube');
    expect(named()).toBe('From YouTube Music');
    expect(pill(/^Play from/)).toBeNull();

    connect(bridge);

    await waitFor(() => expect(pill(/^Play from Spotify$/)).toBeTruthy());
    expect(pressed(/^Play from YouTube\sMusic$/)).toBe('true');
    expect(pressed(/^Play from Spotify$/)).toBe('false');
    expect(named()).toBeUndefined();
  });

  it('asks Rust to switch, and shows what Rust then says plays', async () => {
    const track = song('spotify', 'youtube');
    const bridge = await playing(track, 'youtube');
    connect(bridge);
    await waitFor(() => expect(pill(/^Play from Spotify$/)).toBeTruthy());

    await fireEvent.click(pill(/^Play from Spotify$/) as HTMLElement);

    expect(bridge.commands).toEqual([['switchSource', 'spotify']]);
    expect(pressed(/^Play from Spotify$/)).toBe('false');

    bridge.emitPlayer(
      playerState({ revision: 2, current: { key: 1, track, autoplay: false, alone: false }, service: 'spotify' }),
    );
    await waitFor(() => expect(pressed(/^Play from Spotify$/)).toBe('true'));
  });

  it('offers no other source for a song played by itself, outside the queue', async () => {
    const track = song('spotify', 'youtube');
    const bridge = await openApp();
    connect(bridge);
    bridge.emitPlayer(
      playerState({ current: { key: 1, track, autoplay: false, alone: true }, service: 'spotify' }),
    );
    await bar().findByText(track.title);

    await Promise.resolve();
    expect(pill(/^Play from/)).toBeNull();
    expect(named()).toBe('From Spotify');
  });

  it('offers two streams without the playback account', async () => {
    await playing(song('youtube', 'soundcloud'), 'soundcloud');

    expect(pressed(/^Play from SoundCloud$/)).toBe('true');
    expect(pressed(/^Play from YouTube\sMusic$/)).toBe('false');
  });

  it('only names the service when nothing else can play the song', async () => {
    const bridge = await playing(
      { ...song('spotify', 'soundcloud'), unplayable: 'refused' },
      'spotify',
    );
    connect(bridge);

    await Promise.resolve();
    expect(named()).toBe('From Spotify');
    expect(pill(/^Play from/)).toBeNull();
  });
});

describe('the source badges of a row', () => {
  async function liked(row: TrackRow, bridge = fakeBridge()) {
    bridge.likedIds = [row.id];
    bridge.rowsById.set(row.id, row);
    await openApp(bridge);
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
    await fireEvent.click(await screen.findByRole('radio', { name: 'Liked songs' }));
    const title = await main().findByText(row.title);
    return { bridge, row: within(title.closest('[role="row"]') as HTMLElement) };
  }
  const on = (name: string) => new RegExp(`^Play Harbor Lights on ${name}$`);

  it('plays the song from the badge pressed, and as usual from anywhere else', async () => {
    const { bridge, row } = await liked(song('spotify', 'youtube'));
    connect(bridge);
    await waitFor(() => expect(row.queryByRole('button', { name: on('Spotify') })).toBeTruthy());

    await fireEvent.click(row.getByRole('button', { name: on('Spotify') }));
    await fireEvent.click(row.getByRole('button', { name: on('YouTube\\sMusic') }));
    await fireEvent.click(row.getByRole('button', { name: /^Play Harbor Lights by/ }));

    expect(bridge.commands).toEqual([
      ['playList', { kind: 'liked' }, 0, 't1', 'spotify'],
      ['playList', { kind: 'liked' }, 0, 't1', 'youtube'],
      ['playList', { kind: 'liked' }, 0, 't1'],
    ]);
  });

  it('are plain marks while only one of them can play the song', async () => {
    const { bridge, row } = await liked(song('spotify', 'youtube'));

    expect(row.queryByRole('button', { name: / on / })).toBeNull();
    expect(row.getByTitle('Spotify')).toBeTruthy();

    connect(bridge);
    await waitFor(() => expect(row.queryByRole('button', { name: on('Spotify') })).toBeTruthy());
  });

  it('pass the choice on from the Spotify import', async () => {
    const bridge = fakeBridge();
    bridge.spotify = spotifyImport({ state: 'idle', imported: 1 });
    bridge.spotifySongs = [song('spotify', 'youtube')];
    await openApp(bridge);
    connect(bridge);
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
    await fireEvent.click(await main().findByRole('button', { name: 'Spotify' }));
    await fireEvent.click(main().getByRole('radio', { name: 'Liked songs' }));

    await fireEvent.click(await main().findByRole('button', { name: on('Spotify') }));

    expect(bridge.commands).toEqual([['playList', { kind: 'spotify' }, 0, 't1', 'spotify']]);
  });
});
