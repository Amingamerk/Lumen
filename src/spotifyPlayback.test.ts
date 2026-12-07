import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { SpotifyPlayback } from './lib/ipc';
import { appStores, fakeBridge, playerState, spotifyPlayback } from './lib/testing';

/** The account controls live only on the settings page. */
async function openSettings() {
  const nav = within(screen.getByRole('navigation', { name: 'Main' }));
  await fireEvent.click(await nav.findByRole('link', { name: 'Settings' }));
}

const control = () => screen.findByRole('region', { name: 'Spotify playback' });
const buttons = (region: HTMLElement) =>
  within(region)
    .queryAllByRole('button')
    .map((button) => button.textContent?.trim());
const word = (region: HTMLElement) =>
  region.querySelector('.account-status')?.textContent?.trim();
const text = (region: HTMLElement) => region.textContent?.replace(/\s+/g, ' ') ?? '';

async function openApp(status: Partial<SpotifyPlayback> = {}) {
  const bridge = fakeBridge();
  bridge.spotifyPlayback = spotifyPlayback(status);
  const view = render(App, { props: appStores(bridge) });
  await openSettings();
  const region = await control();
  return { ...view, bridge, region };
}

describe('a Spotify ad', () => {
  it('is told in the player bar when Rust says one was skipped', async () => {
    const { bridge } = await openApp({ connected: true });
    await waitFor(() => expect(bridge.calls).toContain('getPlayerState'));
    const player = within(screen.getByRole('region', { name: 'Player' }));
    bridge.emitPlayer(playerState());
    await player.findByText('Harbor Lights');
    expect(player.queryByText('Spotify ad skipped')).toBeNull();

    bridge.emitSpotifyAdSkipped();

    expect(await player.findByText('Spotify ad skipped')).toBeTruthy();
  });
});

describe('spotify playback account', () => {
  it('sits on the settings page, asks for a separate account and connects on request', async () => {
    const { bridge, region } = await openApp();

    expect(screen.getByRole('main').contains(region)).toBe(true);
    expect(screen.getByRole('navigation', { name: 'Main' }).contains(region)).toBe(false);
    expect(word(region)).toBe('Not connected');
    expect(text(region)).toContain('Use a separate free Spotify account, never your main one.');
    expect(buttons(region)).toEqual(['Connect']);

    await fireEvent.click(within(region).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('checkbox'));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to Spotify' }));

    expect(bridge.commands).toEqual([['connectSpotifyPlayback']]);
    // Rust says when that changes anything.
    expect(word(region)).toBe('Not connected');
  });

  it('asks before it disconnects, and Cancel keeps the account', async () => {
    const { bridge, region } = await openApp({ connected: true });

    await fireEvent.click(within(region).getByRole('button', { name: 'Disconnect' }));

    expect(bridge.commands).toEqual([]);
    await fireEvent.click(within(region).getByRole('button', { name: 'Cancel' }));
    expect(within(region).getByRole('button', { name: 'Disconnect' })).toBeTruthy();
    expect(bridge.commands).toEqual([]);
  });

  it('says that an account is connected and disconnects on request', async () => {
    const { bridge, region } = await openApp({ connected: true });

    expect(word(region)).toBe('Connected');
    expect(text(region)).not.toContain('Use a separate free Spotify account');
    expect(buttons(region)).toEqual(['Disconnect']);

    await fireEvent.click(within(region).getByRole('button', { name: 'Disconnect' }));
    await fireEvent.click(within(region).getByRole('button', { name: 'Yes, disconnect' }));

    expect(bridge.commands).toEqual([['disconnectSpotifyPlayback']]);
  });

  it('follows Rust events, drops an older answer and asks only once', async () => {
    const { bridge, region } = await openApp();

    bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 3, connected: true }));
    await waitFor(() => expect(word(region)).toBe('Connected'));

    bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 2 }));
    await new Promise((done) => setTimeout(done));

    expect(word(region)).toBe('Connected');
    expect(bridge.calls.filter((call) => call === 'getSpotifyPlayback')).toHaveLength(1);
  });

  it('says why a login came to nothing', async () => {
    const problem = 'That account looks like Spotify Premium.';
    const { bridge, region } = await openApp();

    bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 2, problem }));

    await waitFor(() => expect(text(region)).toContain(problem));
    expect(word(region)).toBe('Not connected');
    expect(buttons(region)).toEqual(['Connect']);
  });

  it('says until when playback is paused, and says nothing once it is not', async () => {
    const untilMs = new Date(2026, 10, 30, 14, 5).getTime();
    const { bridge, region } = await openApp({ connected: true });
    expect(text(region)).not.toContain('paused');

    bridge.emitSpotifyPlayback(
      spotifyPlayback({ revision: 2, connected: true, paused: { kind: 'until', untilMs } }),
    );

    const time = new Date(untilMs)
      .toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
      .replace(/\s+/g, ' ');
    await waitFor(() => expect(text(region)).toContain(`Spotify playback paused until ${time}`));
    expect(word(region)).toBe('Connected');

    bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 3, connected: true }));
    await waitFor(() => expect(text(region)).not.toContain('paused'));
  });

  it('offers the playback-account login when a pause needs a fresh login', async () => {
    const { bridge, region } = await openApp({ connected: true, paused: { kind: 'login' } });
    expect(text(region)).toContain('Spotify playback is paused. Log in again to use it.');

    await fireEvent.click(within(region).getByRole('button', { name: 'Log in again' }));
    expect(bridge.commands).toEqual([['connectSpotifyPlayback']]);

    bridge.emitSpotifyPlayback(
      spotifyPlayback({ revision: 2, connected: true, paused: { kind: 'history' } }),
    );

    await waitFor(() =>
      expect(text(region)).toContain(
        'Spotify playback is off: Lumen cannot keep its pacing history.',
      ),
    );
  });

  it('says nothing of a pause while no account is connected', async () => {
    const { region } = await openApp({ paused: { kind: 'login' } });

    expect(text(region)).not.toContain('paused');
  });

  it('shows an alert when a command fails', async () => {
    const { bridge, region } = await openApp();
    bridge.failCommands = 'the window failed';

    await fireEvent.click(within(region).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('checkbox'));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to Spotify' }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('the window failed');
  });

  it('stops listening when the app closes', async () => {
    const { bridge, unmount } = await openApp();
    await waitFor(() => expect(bridge.spotifyPlaybackListeners).toBe(1));

    unmount();

    await waitFor(() => expect(bridge.spotifyPlaybackListeners).toBe(0));
  });
});
