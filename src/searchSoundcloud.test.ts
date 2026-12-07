// SoundCloud songs on the Search view, driven through the whole app against the
// fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { SearchView, SourceFilter, TrackRow } from './lib/ipc';
import { appStores, fakeBridge, searchView, soundcloudStatus, tracks } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const songs = () => within(main().getByRole('region', { name: 'Songs' }));
const text = () => screen.getByRole('main').textContent?.replace(/\s+/g, ' ') ?? '';
const heading = (name: string) => main().findByRole('heading', { name });

const cloud = (title: string, overrides: Partial<TrackRow> = {}): TrackRow => ({
  ...tracks()[0],
  id: title,
  title,
  artists: ['Ada Brook'],
  sources: [{ source: 'soundcloud', badge: 'SC' }],
  ...overrides,
});

async function openSearch(
  filter: SourceFilter,
  view: Partial<SearchView>,
  prepare: (bridge: ReturnType<typeof fakeBridge>) => void = () => {},
) {
  const bridge = fakeBridge();
  bridge.accountStatus = 'connected';
  bridge.soundcloud = soundcloudStatus({ account: 'connected' });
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
  soundcloud: status,
  tracks: [],
});

describe('SoundCloud search', () => {
  it('lists the songs of both services, each with its badge', async () => {
    await openSearch('all', {
      soundcloud: 'results',
      tracks: [tracks()[0], cloud('Rain')],
    });

    await main().findByRole('region', { name: 'Songs' });
    const [first, second] = songs().getAllByRole('listitem');

    expect(within(first).getByText('YT')).toBeTruthy();
    expect(within(second).getByText('SC')).toBeTruthy();
  });

  it('lists SoundCloud songs under its chip, without type chips', async () => {
    await openSearch('soundcloud', {
      youtube: 'idle',
      soundcloud: 'results',
      tracks: [cloud('Rain')],
    });

    await main().findByRole('region', { name: 'Songs' });

    expect(songs().getByRole('button', { name: 'Play Rain by Ada Brook' })).toBeTruthy();
    expect(main().queryByRole('group', { name: 'Type' })).toBeNull();
  });

  it('marks a song that cannot be played and offers nothing to do with it', async () => {
    await openSearch('soundcloud', {
      youtube: 'idle',
      soundcloud: 'results',
      tracks: [cloud('Preview', { unplayable: 'refused' }), cloud('Rain')],
    });

    await main().findByRole('region', { name: 'Songs' });
    const [preview, rain] = songs().getAllByRole('listitem');

    expect(preview.textContent).toContain('Cannot be played');
    expect(within(preview).queryAllByRole('button')).toEqual([]);
    expect(rain.textContent).not.toContain('Cannot be played');
    expect(within(rain).getAllByRole('button', { name: /queue|next/i }).length).toBeGreaterThan(0);
  });

  it.each([
    ['disconnected', 'Connect SoundCloud to search it', 'Connect'],
    ['expired', 'Your SoundCloud session expired', 'Log in again'],
  ] as const)('shows %s with its way back in', async (account, title, action) => {
    const bridge = await openSearch('soundcloud', nothing('blocked'), (bridge) => {
      bridge.soundcloud = soundcloudStatus({ account });
    });
    expect(await heading(title)).toBeTruthy();

    await fireEvent.click(main().getByRole('button', { name: action }));
    // Only a first connection is asked about.
    if (account === 'disconnected') {
      expect(bridge.commands).toEqual([]);
      await fireEvent.click(screen.getByRole('button', { name: 'Continue to SoundCloud' }));
    }

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([['connectSoundcloud']]);
    expect(bridge.searches).toEqual([]);
  });

  it('connects nothing when the notice is cancelled', async () => {
    const bridge = await openSearch('soundcloud', nothing('blocked'), (bridge) => {
      bridge.soundcloud = soundcloudStatus();
    });

    await fireEvent.click(await main().findByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it('closes the notice when the account changes under it', async () => {
    const bridge = await openSearch('soundcloud', nothing('blocked'), (bridge) => {
      bridge.soundcloud = soundcloudStatus();
    });
    await fireEvent.click(await main().findByRole('button', { name: 'Connect' }));
    expect(screen.getByRole('dialog')).toBeTruthy();

    bridge.emitSoundcloud(soundcloudStatus({ revision: 9, account: 'expired' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    bridge.emitSoundcloud(soundcloudStatus({ revision: 10 }));
    await main().findByRole('button', { name: 'Connect' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it('shows a SoundCloud pause with Resume', async () => {
    const bridge = await openSearch('soundcloud', nothing('blocked'), (bridge) => {
      bridge.soundcloud = soundcloudStatus({
        account: 'connected',
        gate: { state: 'paused', reason: 'botCheck' },
      });
    });

    await fireEvent.click(await main().findByRole('button', { name: 'Resume' }));

    expect(text()).toContain('SoundCloud asked for a bot check');
    expect(bridge.commands).toEqual([['resumeSoundcloud']]);
  });

  it.each([
    ['loading', 'Searching SoundCloud…'],
    ['offline', 'Could not reach SoundCloud'],
    ['unexpected', 'SoundCloud gave an unexpected answer'],
    ['noResults', 'No matches for “rain”'],
  ] as const)('explains %s under its chip', async (status, title) => {
    await openSearch('soundcloud', nothing(status));

    expect(await heading(title)).toBeTruthy();
  });

  it.each([
    ['offline', 'Could not reach SoundCloud.'],
    ['unexpected', 'SoundCloud gave an unexpected answer.'],
    ['loading', 'Searching SoundCloud…'],
  ] as const)('keeps the YouTube results when SoundCloud is %s', async (status, note) => {
    await openSearch('all', { soundcloud: status });

    await main().findByRole('region', { name: 'Songs' });

    expect(text()).toContain(note);
  });

  it('points at Settings when a blocked SoundCloud is left out of All', async () => {
    const bridge = await openSearch('all', { soundcloud: 'blocked' });

    await main().findByRole('region', { name: 'Songs' });

    expect(text()).toContain('SoundCloud is not searched right now. Settings says why.');
    expect(text()).not.toContain('sidebar');
    await fireEvent.click(main().getByRole('button', { name: 'Open Settings' }));
    expect(bridge.requested.at(-1)).toEqual({ view: 'settings' });
  });

  it('says nothing about a SoundCloud that was never connected', async () => {
    await openSearch('all', { soundcloud: 'blocked' }, (bridge) => {
      bridge.soundcloud = soundcloudStatus();
    });

    await main().findByRole('region', { name: 'Songs' });

    expect(text()).not.toContain('SoundCloud is not searched');
  });

  it('keeps the SoundCloud results when YouTube Music is signed out', async () => {
    await openSearch(
      'all',
      { youtube: 'blocked', soundcloud: 'results', tracks: [cloud('Rain')] },
      (bridge) => {
        bridge.accountStatus = 'disconnected';
      },
    );

    await main().findByRole('region', { name: 'Songs' });

    await waitFor(() => expect(text()).toContain('YouTube Music is not searched right now.'));
    expect(main().queryByRole('heading', { name: 'Sign in to search YouTube Music' })).toBeNull();
  });

  it('shows the empty result from SoundCloud when YouTube Music is signed out', async () => {
    await openSearch(
      'all',
      nothing('noResults'),
      (bridge) => {
        bridge.accountStatus = 'disconnected';
      },
    );

    expect(await heading('No matches for “rain”')).toBeTruthy();
    expect(main().queryByRole('heading', { name: 'Sign in to search YouTube Music' })).toBeNull();
  });
});
