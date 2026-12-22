// The review list, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import type { Candidate, ReviewRow } from './lib/ipc';
import { appStores, fakeBridge, matching, spotifyImport, spotifyPlayback, tracks } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const dialog = () => within(screen.getByRole('dialog'));
const button = (name: string) => main().getByRole('button', { name });
/** Sends the dialog's search, as Enter in its box does. */
async function send() {
  const form = dialog().getByRole('searchbox').closest('form');
  if (!form) throw new Error('the search box is in no form');
  await fireEvent.submit(form);
}

const candidate = (video: string, title: string): Candidate => ({
  source: 'youtube',
  video,
  title,
  artists: ['Mira Sol'],
  durationMs: 204_000,
});

const song = (id: string, title: string, found: Candidate | null): ReviewRow => ({
  track: {
    ...tracks()[0],
    id,
    title,
    artists: ['Mira Sol'],
    durationMs: 200_000,
    unmatched: found === null,
  },
  candidate: found,
});

async function openReview(rows: ReviewRow[], { connected = false } = {}) {
  const bridge = fakeBridge();
  bridge.review = rows;
  bridge.spotify = spotifyImport({ state: 'done', imported: 1 });
  bridge.spotifyPlayback = spotifyPlayback({ connected });
  render(App, { props: appStores(bridge) });
  await waitFor(() => expect(bridge.calls).toContain('getSpotifyImport'));
  await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
  await fireEvent.click(await main().findByRole('button', { name: 'Spotify' }));
  await fireEvent.click(await main().findByRole('button', { name: 'More import actions' }));
  await fireEvent.click(await screen.findByRole('menuitem', { name: 'Review doubtful matches' }));
  return bridge;
}

const doubtful = () => song('s1', 'Harbor Lights', candidate('video000001', 'Harbor Lights Live'));
const missing = () => song('s2', 'Lamplighter', null);

describe('the review list', () => {
  it('lists doubtful matches with their candidate, and the unmatched songs', async () => {
    await openReview([doubtful(), missing()]);

    expect(await main().findByText('Harbor Lights Live')).toBeTruthy();
    expect(main().getByText('4 s longer', { exact: false })).toBeTruthy();
    expect(main().getByText('No match', { exact: false })).toBeTruthy();
    expect(main().queryByRole('button', { name: 'Accept the match for Lamplighter' })).toBeNull();
    expect(button('Find a song for Lamplighter')).toBeTruthy();
  });

  it('says when the candidate is a SoundCloud song', async () => {
    const found: Candidate = { ...candidate('42', 'Harbor Lights Edit'), source: 'soundcloud' };
    await openReview([song('s1', 'Harbor Lights', found)]);

    expect(await main().findByText('on SoundCloud', { exact: false })).toBeTruthy();
  });

  it('says so when there is nothing to look at', async () => {
    await openReview([]);

    expect(await main().findByText('Nothing to review')).toBeTruthy();
  });

  it('plays and accepts a candidate through Rust', async () => {
    const bridge = await openReview([doubtful()]);

    await fireEvent.click(await main().findByRole('button', { name: 'Play the match for Harbor Lights' }));
    await fireEvent.click(button('Accept the match for Harbor Lights'));

    expect(bridge.commands).toEqual([
      ['playMatch', 's1', 'video000001'],
      ['acceptMatch', 's1', 'video000001'],
    ]);
  });

  it('keeps a doubtful match on Spotify and reads the list again', async () => {
    const bridge = await openReview([doubtful()]);
    await main().findByText('Harbor Lights');
    await fireEvent.pointerEnter(main().getByRole('group', { name: /Review matches/ }));
    bridge.review = [missing()];

    await fireEvent.click(button('Keep the Spotify version for Harbor Lights'));

    expect(bridge.commands).toEqual([['keepSpotifyMatch', 's1']]);
    expect(await main().findByText('Lamplighter')).toBeTruthy();
    await waitFor(() => expect(main().queryByText('Harbor Lights')).toBeNull());
  });

  it('keeps a song without a match on Spotify', async () => {
    const bridge = await openReview([missing()]);
    await main().findByText('Lamplighter');
    bridge.review = [];

    await fireEvent.click(button('Keep the Spotify version for Lamplighter'));

    expect(bridge.commands).toEqual([['keepSpotifyMatch', 's2']]);
    expect(await main().findByText('Nothing to review')).toBeTruthy();
  });

  it('offers no Spotify play while the playback account is not connected', async () => {
    await openReview([doubtful(), missing()]);
    await main().findByText('Lamplighter');

    expect(main().queryByRole('button', { name: /on Spotify$/ })).toBeNull();
  });

  it('plays the Spotify version of any row while the playback account is connected', async () => {
    const bridge = await openReview([doubtful(), missing()], { connected: true });

    await fireEvent.click(await main().findByRole('button', { name: 'Play Harbor Lights on Spotify' }));
    await fireEvent.click(button('Play Lamplighter on Spotify'));

    expect(bridge.commands).toEqual([
      ['playSpotifyMatch', 's1'],
      ['playSpotifyMatch', 's2'],
    ]);
    // The two ways to play a doubtful row are told apart.
    expect(button('Play the match for Harbor Lights').textContent?.trim()).toBe('Play match');
    expect(button('Play Harbor Lights on Spotify').textContent?.trim()).toBe('Play Spotify');
    expect(main().queryByRole('button', { name: 'Play the match for Lamplighter' })).toBeNull();
  });

  it('says why when the Spotify version cannot be played', async () => {
    const bridge = await openReview([missing()], { connected: true });
    bridge.failCommands = 'Spotify’s player cannot start a song now';

    await fireEvent.click(await main().findByRole('button', { name: 'Play Lamplighter on Spotify' }));

    expect((await main().findByRole('alert')).textContent).toContain('cannot start a song now');
  });

  it('reads the list again when matching says something changed', async () => {
    const bridge = await openReview([doubtful()]);
    await main().findByText('Harbor Lights');

    bridge.review = [missing()];
    bridge.emitMatching(matching({ revision: 1, state: 'done' }));

    expect(await main().findByText('Lamplighter')).toBeTruthy();
    await waitFor(() => expect(main().queryByText('Harbor Lights')).toBeNull());
  });

  it('holds the rows still while the pointer is over them', async () => {
    const bridge = await openReview([doubtful()]);
    const title = await main().findByText('Harbor Lights');
    const list = main().getByRole('group', { name: /Review matches/ });

    await fireEvent.pointerEnter(list);
    bridge.review = [missing()];
    bridge.emitMatching(matching({ revision: 1, state: 'done' }));
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(title.isConnected).toBe(true);
    expect(main().queryByText('Lamplighter')).toBeNull();

    await fireEvent.pointerLeave(list);

    expect(await main().findByText('Lamplighter')).toBeTruthy();
  });

  it('reads the list again after an accept, also under the pointer', async () => {
    const bridge = await openReview([doubtful()]);
    await main().findByText('Harbor Lights');
    await fireEvent.pointerEnter(main().getByRole('group', { name: /Review matches/ }));
    bridge.review = [missing()];

    await fireEvent.click(button('Accept the match for Harbor Lights'));

    expect(await main().findByText('Lamplighter')).toBeTruthy();
  });

  it('keeps a refused Keep Spotify reason through a matching revision reload', async () => {
    const bridge = await openReview([doubtful()]);
    bridge.failCommands = 'the Spotify version could not be kept';

    await fireEvent.click(button('Keep the Spotify version for Harbor Lights'));
    expect((await main().findByRole('alert')).textContent).toContain('could not be kept');

    bridge.failCommands = null;
    const reloads = bridge.calls.filter((call) => call === 'getReviewSlice').length;
    bridge.emitMatching(matching({ revision: 1, state: 'matching' }));

    await waitFor(() =>
      expect(bridge.calls.filter((call) => call === 'getReviewSlice').length).toBeGreaterThan(reloads),
    );
    expect(main().getByRole('alert').textContent).toContain('could not be kept');
  });

  it('still says why after an accept Rust refused', async () => {
    const bridge = await openReview([doubtful()]);
    await main().findByText('Harbor Lights');
    bridge.failCommands = 'the match could not be saved';

    await fireEvent.click(button('Accept the match for Harbor Lights'));
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(main().getByRole('alert').textContent).toContain('could not be saved');
  });

  it('replaces a match with a song from a search', async () => {
    const bridge = await openReview([doubtful()]);
    bridge.replacements = [candidate('chosen00001', 'Harbor Lights (Official)')];

    await fireEvent.click(await main().findByRole('button', { name: 'Replace the match for Harbor Lights' }));
    const box = dialog().getByRole('searchbox') as HTMLInputElement;
    expect(box.value).toBe('Harbor Lights Mira Sol');
    // Nothing is asked before the search is sent.
    expect(bridge.commands).toEqual([]);
    await send();
    await fireEvent.click(await dialog().findByRole('button', { name: 'Use Harbor Lights (Official)' }));

    expect(bridge.commands).toEqual([
      ['searchReplacements', 'Harbor Lights Mira Sol'],
      ['replaceMatch', 's1', 'chosen00001'],
    ]);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('keeps the search open and says why when Rust refuses', async () => {
    const bridge = await openReview([missing()]);
    bridge.failCommands = 'requests to YouTube Music are paused';

    await fireEvent.click(await main().findByRole('button', { name: 'Find a song for Lamplighter' }));
    await send();

    expect(await dialog().findByText('requests to YouTube Music are paused', { exact: false })).toBeTruthy();
  });

  it('draws only the rows near the view', async () => {
    await openReview(Array.from({ length: 500 }, (_, n) => song(`s${n}`, `Song ${n}`, null)));

    expect(await main().findByText('Song 0')).toBeTruthy();
    expect(main().getAllByRole('listitem').length).toBeLessThan(40);
  });
});
