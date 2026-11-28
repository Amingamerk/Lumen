// The Spotify import, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { SpotifyImport, TrackRow } from './lib/ipc';
import { appStores, fakeBridge, matching, spotifyImport, tracks } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const button = (name: string) => main().getByRole('button', { name });
const noButton = (name: string | RegExp) => main().queryByRole('button', { name });

const unmatched = (title: string, id: string): TrackRow => ({
  ...tracks()[0],
  id,
  title,
  unmatched: true,
  sources: [{ source: 'spotify', badge: 'SP' }],
});

async function openImport(bridge = fakeBridge()) {
  render(App, { props: appStores(bridge) });
  await waitFor(() => expect(bridge.calls).toContain('getSpotifyImport'));
  await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
  await fireEvent.click(await screen.findByRole('radio', { name: 'Imported from Spotify' }));
  return bridge;
}

function withState(change: Partial<SpotifyImport> & Pick<SpotifyImport, 'state'>) {
  const bridge = fakeBridge();
  bridge.spotify = spotifyImport(change);
  return bridge;
}

describe('the Spotify import', () => {
  it('offers the import and asks Rust for it', async () => {
    const bridge = await openImport();

    await fireEvent.click(button('Import from Spotify'));

    expect(bridge.commands).toEqual([['importFromSpotify']]);
    expect(main().getByText('Nothing imported yet')).toBeTruthy();
  });

  it('shows the progress and the songs as they arrive', async () => {
    const bridge = await openImport();

    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    bridge.emitSpotify(spotifyImport({ revision: 1, state: 'importing', imported: 1, read: 1, total: 2 }));

    expect(await main().findByText('Importing: 1 of 2 songs')).toBeTruthy();
    expect(await main().findByText('Harbor Lights')).toBeTruthy();
    expect(noButton('Import from Spotify')).toBeNull();

    bridge.spotifySongs = [...bridge.spotifySongs, unmatched('Lamplighter', 's2')];
    bridge.emitSpotify(spotifyImport({ revision: 2, state: 'done', imported: 2, total: 2 }));

    expect(await main().findByText('Lamplighter')).toBeTruthy();
    expect(main().getByText('Import finished')).toBeTruthy();
    expect(button('Import from Spotify')).toBeTruthy();
  });

  it('lists imported songs as not matched yet, with nothing that plays them', async () => {
    const bridge = withState({ state: 'idle', imported: 1 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);

    const title = await main().findByText('Harbor Lights');
    const row = within(title.closest('[role="row"]') as HTMLElement);

    expect(row.getByText('Not matched yet')).toBeTruthy();
    expect(row.queryAllByRole('button')).toEqual([]);
    expect(title.closest('[data-unmatched]')).toBeTruthy();
  });

  it.each([
    [{ state: 'coolingDown', untilMs: 0 } as const, /slow down/, null],
    [{ state: 'paused' } as const, /paused/, 'Resume import'],
    [
      { state: 'stopped', message: 'Lumen could not reach Spotify' } as const,
      /could not reach Spotify/,
      'Try again',
    ],
    [{ state: 'expired' } as const, /sign-in expired/, 'Log in again'],
  ])('says why it waits, and can be cancelled: %o', async (state, words, action) => {
    const bridge = await openImport(withState(state));

    expect(await main().findByText(words)).toBeTruthy();
    if (action) await fireEvent.click(button(action));
    await fireEvent.click(button('Cancel import'));

    expect(bridge.commands).toEqual([
      ...(action ? [['importFromSpotify']] : []),
      ['cancelSpotifyImport'],
    ]);
  });

  it('keeps the list at its length while the next songs load', async () => {
    const bridge = withState({ revision: 1, state: 'importing', imported: 1, read: 1 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);
    await main().findByText('Harbor Lights');

    // The next slice never arrives.
    bridge.getSpotifySlice = () => new Promise(() => {});
    bridge.emitSpotify(spotifyImport({ revision: 2, state: 'importing', imported: 120, read: 120 }));

    const table = main().getByRole('table');
    await waitFor(() => expect(table.getAttribute('aria-rowcount')).toBe('121'));
  });

  it('asks for the songs again only when more have been read', async () => {
    const bridge = withState({ revision: 1, state: 'importing', imported: 1, read: 1 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);
    await main().findByText('Harbor Lights');
    const asked = () => bridge.calls.filter((call) => call === 'getSpotifySlice').length;
    const before = asked();

    bridge.emitSpotify(
      spotifyImport({ revision: 2, state: 'coolingDown', untilMs: 0, imported: 1, read: 1 }),
    );
    await main().findByText(/slow down/);

    expect(asked()).toBe(before);
    bridge.emitSpotify(spotifyImport({ revision: 3, state: 'importing', imported: 1, read: 2 }));
    await waitFor(() => expect(asked()).toBe(before + 1));
  });

  it('ignores an event older than what it has heard', async () => {
    const bridge = await openImport(withState({ revision: 5, state: 'paused' }));
    await main().findByText(/paused/);

    bridge.emitSpotify(spotifyImport({ revision: 4, state: 'done' }));
    bridge.emitSpotify(spotifyImport({ revision: 6, state: 'expired' }));

    expect(await main().findByText(/sign-in expired/)).toBeTruthy();
    expect(main().queryByText('Import finished')).toBeNull();
  });

  it('shows how far matching is, and plays a song once it is matched', async () => {
    const bridge = withState({ state: 'done', imported: 2000 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);
    const title = await main().findByText('Harbor Lights');

    bridge.spotifySongs = [{ ...unmatched('Harbor Lights', 's1'), unmatched: undefined }];
    bridge.emitMatching(matching({ revision: 1, state: 'matching', matched: 312, total: 2000 }));

    expect(await main().findByText('312 of 2,000 matched')).toBeTruthy();
    const play = await main().findByRole('button', { name: /^Play Harbor Lights/ });
    expect(title.closest('[data-unmatched]')).toBeNull();
    await fireEvent.click(play);
    expect(bridge.commands).toEqual([['playList', { kind: 'spotify' }, 0, 's1']]);
  });

  it.each([
    [{ state: 'coolingDown', untilMs: 0 } as const, /Matching goes on after/, false],
    [
      { state: 'waiting', message: 'Log in to YouTube Music to match your songs' } as const,
      /Log in to YouTube Music/,
      true,
    ],
  ])('says why matching waits: %o', async (state, words, resumable) => {
    const bridge = withState({ state: 'done', imported: 1 });
    bridge.matching = matching({ ...state, total: 1 });
    await openImport(bridge);

    expect(await main().findByText(words)).toBeTruthy();
    if (!resumable) return expect(noButton('Resume matching')).toBeNull();
    await fireEvent.click(button('Resume matching'));

    expect(bridge.commands).toEqual([['resumeMatching']]);
  });

  it('ignores a matching event older than what it has heard', async () => {
    const bridge = withState({ state: 'done', imported: 3 });
    bridge.matching = matching({ revision: 5, state: 'done', matched: 2, total: 3 });
    await openImport(bridge);
    await main().findByText('2 of 3 matched');

    bridge.emitMatching(matching({ revision: 4, state: 'matching', matched: 1, total: 3 }));
    bridge.emitMatching(matching({ revision: 6, state: 'done', matched: 3, total: 3 }));

    expect(await main().findByText('3 of 3 matched')).toBeTruthy();
  });

  it('says in the tab when the import is not available', async () => {
    const bridge = fakeBridge();
    bridge.failSpotify = 'there is no library to import into';
    await openImport(bridge);

    expect(await main().findByText(/there is no library to import into/)).toBeTruthy();
  });
});
