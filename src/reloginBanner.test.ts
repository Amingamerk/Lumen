// The banner for a session that is over, driven through the whole app.
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import {
  appStores,
  fakeBridge,
  soundcloudStatus,
  spotifyImport,
  spotifyPlayback,
} from './lib/testing';

type FakeBridge = ReturnType<typeof fakeBridge>;

async function openApp(set: (bridge: FakeBridge) => void) {
  const bridge = fakeBridge();
  set(bridge);
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  return bridge;
}

const login = (service: string) =>
  screen.queryByRole('button', { name: `Log in again to ${service}` });

describe('the log in again banner', () => {
  it.each([
    [
      'YouTube Music',
      'signIn',
      (bridge: FakeBridge) => {
        bridge.accountStatus = 'expired';
      },
      (bridge: FakeBridge) => bridge.emitAccount('connected'),
    ],
    [
      'SoundCloud',
      'connectSoundcloud',
      (bridge: FakeBridge) => {
        bridge.soundcloud = soundcloudStatus({ account: 'expired' });
      },
      (bridge: FakeBridge) =>
        bridge.emitSoundcloud(soundcloudStatus({ revision: 9, account: 'connected' })),
    ],
    [
      'Spotify playback',
      'connectSpotifyPlayback',
      (bridge: FakeBridge) => {
        bridge.spotifyPlayback = spotifyPlayback({ connected: true, paused: { kind: 'login' } });
      },
      (bridge: FakeBridge) =>
        bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 9, connected: true })),
    ],
  ] as const)(
    'names %s, opens its login and clears once logged in',
    async (service, command, expire, loggedIn) => {
      const bridge = await openApp(expire);
      const button = await screen.findByRole('button', { name: `Log in again to ${service}` });
      expect(screen.getByText(`${service} needs a new login.`)).toBeTruthy();

      await fireEvent.click(button);
      expect(bridge.commands).toEqual([[command]]);

      loggedIn(bridge);
      await waitFor(() => expect(login(service)).toBeNull());
      expect(screen.queryByText(`${service} needs a new login.`)).toBeNull();
    },
  );

  it.each([
    [
      'an expired Spotify import',
      (bridge: FakeBridge) => {
        bridge.spotify = spotifyImport({ state: 'expired' });
      },
    ],
    [
      'a Spotify cool-down',
      (bridge: FakeBridge) => {
        bridge.spotifyPlayback = spotifyPlayback({
          connected: true,
          paused: { kind: 'until', untilMs: Date.now() + 60_000 },
        });
      },
    ],
    ['disconnected services', () => {}],
  ])('stays away for %s', async (_what, set) => {
    await openApp(set);

    expect(screen.queryByText(/needs a new login/)).toBeNull();
  });
});
