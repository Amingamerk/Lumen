import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { fakeBridge, matching, spotifyImport } from '../testing';
import { SpotifyStore } from '../stores/spotify.svelte';
import type { Matching, SpotifyImport as SpotifyImportState } from '../ipc';
import SpotifyImport from './SpotifyImport.svelte';

vi.mock('../ipc', async (original) => ({
  ...(await original<typeof import('../ipc')>()),
}));

interface Options {
  error?: string | null;
  matching?: Matching | null;
}

function open(status: SpotifyImportState | null, options: Options = {}) {
  const bridge = fakeBridge();
  const spotify = new SpotifyStore(bridge);
  spotify.status = status;
  spotify.error = options.error ?? null;
  spotify.matching = options.matching ?? null;
  const onplay = vi.fn();
  render(SpotifyImport, { spotify, onplay });
  return { bridge, spotify, onplay };
}

describe('SpotifyImport', () => {
  it('offers to start the import and shows the empty state while none has come in', async () => {
    const { bridge } = open(spotifyImport({ state: 'idle' }));

    expect(screen.getByText('Nothing imported yet')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Import from Spotify' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Import from Spotify' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to Spotify' }));
    expect(bridge.commands).toEqual([['importFromSpotify']]);
  });

  it('says the import is not available and offers nothing when it failed', () => {
    open(null, { error: 'there is no library to import into' });

    expect(screen.getByText(/The Spotify import is not available. Details: there is no library/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Import from Spotify' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Cancel import' })).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('says how far the liked songs have been read', async () => {
    open(spotifyImport({ state: 'importing', imported: 0, read: 3, total: null, playlists: null }));

    expect(await screen.findByText(/Importing your liked songs/)).toBeTruthy();
  });

  it('says how far the playlists have come', async () => {
    open(spotifyImport({ state: 'importing', imported: 0, read: 2, total: 2, playlists: { done: 1, total: 3 } }));

    expect(await screen.findByText('Importing playlists: 1 of 3')).toBeTruthy();
  });

  it('says how far the liked songs have been read of the whole list', async () => {
    open(spotifyImport({ state: 'importing', imported: 0, read: 2, total: 5, playlists: null }));

    expect(await screen.findByText('Importing: 2 of 5 songs')).toBeTruthy();
  });

  it('offers to go on after a pause and to cancel while it runs', async () => {
    const { bridge } = open(spotifyImport({ state: 'paused', imported: 0, read: 1, total: 2, playlists: null, signInKept: false }));

    expect(await screen.findByText(/The import is paused/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Resume import' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Cancel import' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Resume import' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel import' }));
    expect(bridge.commands).toEqual([['importFromSpotify'], ['cancelSpotifyImport']]);
  });

  it('offers to try again after the import stopped', async () => {
    const { bridge } = open(
      spotifyImport({ state: 'stopped', message: 'Lumen could not reach Spotify', imported: 0, read: 2, total: 2, playlists: null, signInKept: false }),
    );

    expect(await screen.findByText(/The import stopped: Lumen could not reach Spotify/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Try again' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(bridge.commands).toEqual([['importFromSpotify']]);
  });

  it('offers to log in again after the sign-in expired', async () => {
    const { bridge } = open(
      spotifyImport({ state: 'expired', imported: 0, read: 2, total: 2, playlists: null, signInKept: false }),
    );

    expect(await screen.findByText(/Your Spotify sign-in expired/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Log in again' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Log in again' }));
    expect(bridge.commands).toEqual([['importFromSpotify']]);
  });

  it('offers to cancel while an import runs and not to start another', async () => {
    const { bridge } = open(spotifyImport({ state: 'importing', imported: 0, read: 1, total: 2, playlists: null, signInKept: false }));

    expect(await screen.findByText('Importing: 1 of 2 songs')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Import from Spotify' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: 'Cancel import' }));
    expect(bridge.commands).toEqual([['cancelSpotifyImport']]);
  });

  it('offers to forget a kept sign-in instead of cancelling the done import', async () => {
    const { bridge } = open(spotifyImport({ state: 'done', imported: 0, read: 1, total: 1, playlists: null, signInKept: true }));

    expect(await screen.findByText('Import finished')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Forget Spotify sign-in' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Forget Spotify sign-in' }));
    expect(bridge.commands).toEqual([['cancelSpotifyImport']]);
  });

  it('does not offer a cancel for a done import', async () => {
    open(spotifyImport({ state: 'done', imported: 0, read: 1, total: 1, playlists: null, signInKept: false }));

    expect(await screen.findByText('Import finished')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Import from Spotify' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Cancel import' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Forget Spotify sign-in' })).toBeNull();
  });

  it('says why the cool-down will end and can be cancelled', async () => {
    const untilMs = new Date(2026, 10, 30, 14, 5).getTime();
    const { bridge } = open(
      spotifyImport({ state: 'coolingDown', untilMs, imported: 0, read: 1, total: 2, playlists: null, signInKept: false }),
    );
    const time = new Date(untilMs).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

    expect(
      await screen.findByText(`Spotify asked Lumen to slow down. The import goes on after ${time}.`),
    ).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Resume import' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: 'Cancel import' }));
    expect(bridge.commands).toEqual([['cancelSpotifyImport']]);
  });

  it('says why matching waits and can resume it', async () => {
    const { bridge } = open(
      spotifyImport({ state: 'done', imported: 0, read: 3, total: 3, playlists: null, signInKept: false }),
      { matching: matching({ state: 'waiting', message: 'Log in to YouTube Music to match your songs', total: 3 }) },
    );

    expect(await screen.findByText(/Matching waits: Log in to YouTube Music/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Resume matching' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Resume matching' }));
    expect(bridge.commands).toEqual([['resumeMatching']]);
  });

  it('says how many of the imported songs matched', async () => {
    open(
      spotifyImport({ state: 'done', imported: 0, read: 3, total: 3, playlists: null, signInKept: false }),
      { matching: matching({ state: 'done', matched: 2, total: 3 }) },
    );

    expect(await screen.findByText('2 of 3 matched')).toBeTruthy();
  });

  it('sends nothing when the notice is cancelled or escaped', async () => {
    const { bridge } = open(spotifyImport({ state: 'idle' }));

    await fireEvent.click(screen.getByRole('button', { name: 'Import from Spotify' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Import from Spotify' }));
    await fireEvent.keyDown(document.body, { key: 'Escape' });

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it('imports with a kept sign-in without the notice', async () => {
    const { bridge } = open(
      spotifyImport({ state: 'done', imported: 0, read: 1, total: 1, playlists: null, signInKept: true }),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Import from Spotify' }));

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([['importFromSpotify']]);
  });
});
