import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fakeBridge, serviceStatus, soundcloudStatus, spotifyImport, spotifyPlayback } from '../lib/testing';
import { AccountStore } from '../lib/stores/account.svelte';
import { AboutStore } from '../lib/stores/about.svelte';
import { AudioSettingsStore } from '../lib/stores/audioSettings.svelte';
import { LibraryStore } from '../lib/stores/library.svelte';
import { LogsStore } from '../lib/stores/logs.svelte';
import { PlaylistsStore } from '../lib/stores/playlists.svelte';
import { SoundcloudStore } from '../lib/stores/soundcloud.svelte';
import { SpotifyStore } from '../lib/stores/spotify.svelte';
import { SpotifyPlaybackStore } from '../lib/stores/spotifyPlayback.svelte';
import { BackupsStore } from '../lib/stores/backups.svelte';
import { TrayStore } from '../lib/stores/tray.svelte';
import { UpdatesStore } from '../lib/stores/updates.svelte';
import { YoutubeStore } from '../lib/stores/youtube.svelte';
import Settings from './Settings.svelte';

function open(bridge = fakeBridge()) {
  bridge.spotifyPlayback = spotifyPlayback({ connected: true });
  const account = new AccountStore(bridge);
  const youtube = new YoutubeStore(bridge);
  const soundcloud = new SoundcloudStore(bridge);
  const spotify = new SpotifyStore(bridge);
  const spotifyAccount = new SpotifyPlaybackStore(bridge);
  account.status = 'disconnected';
  youtube.status = serviceStatus();
  soundcloud.status = soundcloudStatus({ account: 'connected', name: 'night owl' });
  spotify.status = spotifyImport({ state: 'idle' });
  spotifyAccount.status = spotifyPlayback({ connected: true });
  const updates = new UpdatesStore(bridge);
  updates.ytdlpAutoUpdate = true;
  const tray = new TrayStore(bridge);
  tray.closeToTray = true;
  const backups = new BackupsStore(bridge);
  const said: string[] = [];
  void backups.connect({ say: (m) => said.push(m), warn: (m) => said.push(`warn: ${m}`) });
  const logs = new LogsStore(bridge);
  const about = new AboutStore(bridge);
  const audioSettings = new AudioSettingsStore(bridge);
  audioSettings.loudnessNormalization = false;
  audioSettings.equalizer = { enabled: false, preset: 'Flat', bands: [0, 0, 0, 0, 0, 0] };
  audioSettings.crossfadeSecs = 0;
  audioSettings.audioDevice = 'auto';
  audioSettings.audioDevices = bridge.audioDevices;
  const library = new LibraryStore(bridge);
  const playlists = new PlaylistsStore(bridge);
  render(Settings, {
    account,
    audioSettings,
    youtube,
    soundcloud,
    spotify,
    spotifyAccount,
    updates,
    tray,
    backups,
    logs,
    about,
    playlists,
    get privateSession() {
      return library.privateSession;
    },
    onprivatesession: (enabled) => library.setPrivateSession(enabled),
  });
  const accounts = screen.getByRole('region', { name: 'Accounts' });
  return {
    bridge,
    accounts,
    account,
    audioSettings,
    library,
    soundcloud,
    spotifyAccount,
    updates,
    tray,
    said,
    logs,
    playlists,
  };
}

describe('Settings', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('copies the diagnostics from Rust and says so, under About', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    const { bridge } = open();
    const about = screen.getByRole('region', { name: 'About' });

    await fireEvent.click(within(about).getByRole('button', { name: 'Copy diagnostics' }));

    expect(await within(about).findByText('Copied')).toBeTruthy();
    expect(bridge.commands).toEqual([['getDiagnostics']]);
    expect(writeText).toHaveBeenCalledWith('Lumen diagnostics');
  });

  it('shows why the diagnostics were not copied', async () => {
    const writeText = vi.fn().mockRejectedValue('the clipboard is not available');
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    open();
    const about = screen.getByRole('region', { name: 'About' });

    await fireEvent.click(within(about).getByRole('button', { name: 'Copy diagnostics' }));

    const alert = await within(about).findByRole('alert');
    expect(alert.textContent).toContain('the clipboard is not available');
    expect(within(about).queryByText('Copied')).toBeNull();
  });

  it('shows its title and a section for accounts, playback and about', () => {
    open();

    expect(screen.getByRole('heading', { level: 1 }).textContent?.trim()).toBe('Settings');
    for (const name of ['Accounts', 'Playback', 'About']) {
      const region = screen.getByRole('region', { name });
      expect(within(region).getByRole('heading', { level: 2, name })).toBeTruthy();
    }
  });

  it('lists hidden and deleted imported playlists, each with a way back', async () => {
    const bridge = fakeBridge();
    bridge.lists[0].hidden = true;
    bridge.ignored = [{ kind: 'spotify', remoteId: 'abc', name: 'Road trip', ignoredAt: 5 }];
    open(bridge);

    // Both lists start folded away, with their counts.
    const hiddenToggle = await screen.findByRole('button', { name: 'Hidden playlists (1)' });
    const deletedToggle = screen.getByRole('button', { name: 'Deleted imported playlists (1)' });
    expect(hiddenToggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByRole('button', { name: 'Show Night shift again' })).toBeNull();
    expect(screen.queryByText('Road trip')).toBeNull();

    await fireEvent.click(hiddenToggle);
    await fireEvent.click(deletedToggle);
    expect(hiddenToggle.getAttribute('aria-expanded')).toBe('true');
    const unhide = await screen.findByRole('button', { name: 'Show Night shift again' });
    expect((await screen.findByText('Road trip')).textContent).toContain('Road trip');
    await fireEvent.click(unhide);
    await fireEvent.click(screen.getByRole('button', { name: 'Import Road trip again' }));

    expect(bridge.commands).toEqual([
      ['setPlaylistHidden', 'night-shift', false],
      ['unignorePlaylist', 'spotify', 'abc'],
    ]);
    expect(await screen.findByText('No playlists are hidden.')).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: /^Deleted imported playlists/ })).toBeNull(),
    );
    expect(screen.queryByText('No imported playlists were deleted.')).toBeNull();
  });

  it('shows every service connection under Accounts', () => {
    const { accounts } = open();

    for (const name of ['YouTube Music', 'SoundCloud', 'Spotify import', 'Spotify playback']) {
      expect(within(accounts).getByRole('region', { name })).toBeTruthy();
    }
    const soundcloud = within(accounts).getByRole('region', { name: 'SoundCloud' });
    expect(within(soundcloud).getByText('Connected as night owl')).toBeTruthy();
    const playback = within(accounts).getByRole('region', { name: 'Spotify playback' });
    expect(within(playback).getByRole('status').textContent?.trim()).toBe('Connected');
  });

  it('sends each connect action to Rust through the stores', async () => {
    const { bridge, accounts } = open();

    const youtube = within(accounts).getByRole('region', { name: 'YouTube Music' });
    await fireEvent.click(within(youtube).getByRole('button', { name: 'Sign in' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to YouTube Music' }));
    const spotify = within(accounts).getByRole('region', { name: 'Spotify import' });
    await fireEvent.click(within(spotify).getByRole('button', { name: 'Import from Spotify' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to Spotify' }));

    expect(bridge.commands).toEqual([['signIn'], ['importFromSpotify']]);
  });

  it('does nothing when Disconnect all services is cancelled', async () => {
    const { bridge, accounts } = open();

    await fireEvent.click(within(accounts).getByRole('button', { name: 'Disconnect all services' }));
    await fireEvent.click(within(accounts).getByRole('button', { name: 'Cancel' }));

    expect(bridge.commands).toEqual([]);
    expect(within(accounts).getByRole('button', { name: 'Disconnect all services' })).toBeTruthy();
  });

  it('disconnects every service through one command after confirmation', async () => {
    const { bridge, accounts } = open();

    await fireEvent.click(within(accounts).getByRole('button', { name: 'Disconnect all services' }));
    await fireEvent.click(within(accounts).getByRole('button', { name: 'Yes, disconnect all' }));

    expect(bridge.commands).toEqual([['disconnectAllServices']]);
  });

  it('shows a failure from the disconnect-all command', async () => {
    const { bridge, accounts } = open();
    bridge.disconnectAllResult = [
      { service: 'YouTube Music', message: 'could not clear credentials' },
      { service: 'Spotify playback', message: 'profile is in use' },
    ];

    await fireEvent.click(within(accounts).getByRole('button', { name: 'Disconnect all services' }));
    await fireEvent.click(within(accounts).getByRole('button', { name: 'Yes, disconnect all' }));

    const alert = await within(accounts).findByRole('alert');
    expect(alert.textContent).toContain(
      'YouTube Music: could not clear credentials; Spotify playback: profile is in use',
    );
    expect(bridge.commands).toEqual([['disconnectAllServices']]);
  });

  it('disconnects SoundCloud after the second answer', async () => {
    const { bridge, accounts } = open();

    const soundcloud = within(accounts).getByRole('region', { name: 'SoundCloud' });
    await fireEvent.click(within(soundcloud).getByRole('button', { name: 'Disconnect' }));
    await fireEvent.click(within(soundcloud).getByRole('button', { name: 'Yes, disconnect' }));

    expect(bridge.commands).toEqual([['disconnectSoundcloud']]);
  });

  it('follows the stores when Rust reports a change', async () => {
    const { accounts, account, spotifyAccount } = open();

    account.status = 'connected';
    spotifyAccount.status = spotifyPlayback({ connected: false });

    const youtube = within(accounts).getByRole('region', { name: 'YouTube Music' });
    expect(await within(youtube).findByRole('button', { name: 'Disconnect' })).toBeTruthy();
    const playback = within(accounts).getByRole('region', { name: 'Spotify playback' });
    expect(within(playback).getByRole('status').textContent?.trim()).toBe('Not connected');
  });

  it('leaves out the Spotify import songs, which live in the Library', () => {
    const { accounts } = open();

    expect(within(accounts).queryByText('Nothing imported yet')).toBeNull();
  });

  it('turns the yt-dlp update off and on under Playback', async () => {
    const { bridge, updates } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole('switch', { name: 'Update yt-dlp automatically' });
    expect((toggle as HTMLInputElement).checked).toBe(true);

    await fireEvent.click(toggle);
    expect(bridge.commands).toEqual([['setYtdlpAutoUpdate', false]]);
    expect(updates.ytdlpAutoUpdate).toBe(false);
    expect((toggle as HTMLInputElement).checked).toBe(false);

    await fireEvent.click(toggle);
    expect(bridge.commands).toEqual([
      ['setYtdlpAutoUpdate', false],
      ['setYtdlpAutoUpdate', true],
    ]);
  });

  it('turns the background library update off and on, and shows it on by default', async () => {
    const { bridge, updates } = open();
    const section = screen.getByRole('region', { name: 'Library updates' });
    const toggle = within(section).getByRole('switch', {
      name: 'Update library in the background',
    });
    await waitFor(() => expect(updates.libraryAutoUpdate).toBe(true));
    expect((toggle as HTMLInputElement).checked).toBe(true);

    await fireEvent.click(toggle);

    expect(bridge.commands).toContainEqual(['setAutoUpdateLibrary', false]);
    expect(updates.libraryAutoUpdate).toBe(false);
    expect((toggle as HTMLInputElement).checked).toBe(false);
  });

  it('turns keeping Lumen in the tray off and on under Playback', async () => {
    const { bridge, tray } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole('switch', {
      name: 'Keep playing in the tray when the window is closed',
    });
    expect((toggle as HTMLInputElement).checked).toBe(true);

    await fireEvent.click(toggle);
    expect(bridge.commands).toEqual([['setCloseToTray', false]]);
    expect(tray.closeToTray).toBe(false);
    expect((toggle as HTMLInputElement).checked).toBe(false);
  });

  it('turns the tray switch back when Rust refuses the change', async () => {
    const { bridge, tray } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole('switch', {
      name: 'Keep playing in the tray when the window is closed',
    });
    bridge.failCommands = 'the library is not open';

    await fireEvent.click(toggle);

    await waitFor(() => expect(tray.error).toBe('the library is not open'));
    expect(tray.closeToTray).toBe(true);
    expect((toggle as HTMLInputElement).checked).toBe(true);
  });

  it('turns the yt-dlp switch back when Rust refuses the change', async () => {
    const { bridge, updates } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole('switch', { name: 'Update yt-dlp automatically' });
    bridge.failCommands = 'the library is not open';

    await fireEvent.click(toggle);

    await waitFor(() => expect(updates.error).toBe('the library is not open'));
    expect(updates.ytdlpAutoUpdate).toBe(true);
    expect((toggle as HTMLInputElement).checked).toBe(true);
  });

  it('turns Spotify web playback off and on beside the playback account', async () => {
    const { bridge, accounts, spotifyAccount } = open();
    const playback = within(accounts).getByRole('region', { name: 'Spotify playback' });
    const toggle = within(playback).getByRole<HTMLInputElement>('switch', {
      name: "Play Spotify songs through Spotify's web player",
    });
    // Not known until Rust has answered.
    expect(toggle.disabled).toBe(true);
    await spotifyAccount.connect();
    await waitFor(() => expect(toggle.disabled).toBe(false));
    expect(toggle.checked).toBe(true);
    expect(spotifyAccount.playable).toBe(true);

    await fireEvent.click(toggle);
    expect(bridge.commands).toEqual([['setSpotifyWebPlayback', false]]);
    await waitFor(() => expect(spotifyAccount.playable).toBe(false));
    expect(toggle.checked).toBe(false);

    await fireEvent.click(toggle);
    await waitFor(() => expect(spotifyAccount.playable).toBe(true));
    expect(toggle.checked).toBe(true);
  });

  it('turns the Spotify web playback switch back when Rust refuses the change', async () => {
    const { bridge, accounts, spotifyAccount } = open();
    await spotifyAccount.connect();
    const toggle = within(accounts).getByRole<HTMLInputElement>('switch', {
      name: "Play Spotify songs through Spotify's web player",
    });
    await waitFor(() => expect(toggle.disabled).toBe(false));
    bridge.failCommands = 'the library is not open';

    await fireEvent.click(toggle);

    await waitFor(() => expect(spotifyAccount.error).toBe('the library is not open'));
    expect(spotifyAccount.webPlayback).toBe(true);
    expect(toggle.checked).toBe(true);
  });

  it('backs the library up and opens the backups folder through Rust', async () => {
    const { bridge, said } = open();
    const region = screen.getByRole('region', { name: 'Library backups' });
    expect(region.textContent).toContain('library.db');

    await fireEvent.click(within(region).getByRole('button', { name: 'Back up now' }));
    await fireEvent.click(within(region).getByRole('button', { name: 'Open backups folder' }));

    await waitFor(() =>
      expect(bridge.commands).toEqual([['backUpLibrary'], ['openBackupsFolder']]),
    );
    expect(said).toEqual([expect.stringContaining('Backed up the library')]);
  });

  it('shows Rust-reported versions and opens the licences folder through Rust', async () => {
    const { bridge } = open();
    const about = screen.getByRole('region', { name: 'About' });

    expect(await within(about).findByText('Lumen 1.0.0')).toBeTruthy();
    expect(within(about).getByText('yt-dlp 2026.11.23 (bundled)')).toBeTruthy();
    expect(within(about).getByText('Deno v2.9.8')).toBeTruthy();
    expect(within(about).queryByText(/rejected/i)).toBeNull();

    await fireEvent.click(within(about).getByRole('button', { name: 'Open licences folder' }));
    expect(bridge.commands).toContainEqual(['openLicensesFolder']);
  });

  it('hides the licences action when Rust says the folder is unavailable', async () => {
    const bridge = fakeBridge();
    bridge.aboutInfo = { ...bridge.aboutInfo, licensesAvailable: false };
    open(bridge);
    const about = screen.getByRole('region', { name: 'About' });

    expect(await within(about).findByText('Lumen 1.0.0')).toBeTruthy();
    expect(within(about).queryByRole('button', { name: 'Open licences folder' })).toBeNull();
  });

  it('explains when a rejected yt-dlp update fell back to the bundled copy', async () => {
    const bridge = fakeBridge();
    bridge.aboutInfo = {
      ...bridge.aboutInfo,
      ytdlpUpdateRejected: true,
      ytdlpSource: 'bundled',
    };
    open(bridge);
    expect(await screen.findByText(/updated yt-dlp was rejected/i)).toBeTruthy();
  });

  it('opens the logs folder through Rust, under About', async () => {
    const { bridge } = open();
    const about = screen.getByRole('region', { name: 'About' });

    await fireEvent.click(within(about).getByRole('button', { name: 'Open logs folder' }));

    expect(bridge.commands).toEqual([['openLogsFolder']]);
  });

  it('shows why the logs folder did not open', async () => {
    const { bridge, logs } = open();
    bridge.failCommands = 'the logs folder could not be opened: access denied';
    const about = screen.getByRole('region', { name: 'About' });

    await fireEvent.click(within(about).getByRole('button', { name: 'Open logs folder' }));

    await waitFor(() => expect(logs.error).toBe('the logs folder could not be opened: access denied'));
  });

  it('uses h3 headings for service cards under h2 Accounts and clickable switch labels', async () => {
    const { bridge, accounts } = open();
    for (const name of ['YouTube Music', 'SoundCloud', 'Spotify import', 'Spotify playback']) {
      expect(within(accounts).getByRole('heading', { level: 3, name })).toBeTruthy();
    }

    const playback = screen.getByRole('region', { name: 'Playback' });
    await fireEvent.click(within(playback).getByText('Update yt-dlp automatically'));
    expect(bridge.commands).toContainEqual(['setYtdlpAutoUpdate', false]);
  });

  it('toggles loudness normalization and reverts on failure under Playback', async () => {
    const { bridge, audioSettings } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole<HTMLInputElement>('switch', {
      name: 'Normalize loudness',
    });
    expect(toggle.checked).toBe(false);
    expect(playback.textContent).toContain('YouTube Music and SoundCloud');

    await fireEvent.click(toggle);
    expect(bridge.commands).toEqual([['setLoudnessNormalization', true]]);
    expect(audioSettings.loudnessNormalization).toBe(true);
    expect(toggle.checked).toBe(true);

    bridge.failCommands = 'the library is not open';
    await fireEvent.click(toggle);
    await waitFor(() => expect(audioSettings.error).toBe('the library is not open'));
    expect(audioSettings.loudnessNormalization).toBe(true);
    expect(toggle.checked).toBe(true);
  });

  it('keeps loudness normalization and the equalizer apart under Playback', async () => {
    const { bridge, audioSettings } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    await fireEvent.click(within(playback).getByRole('switch', { name: 'Equalizer' }));
    await fireEvent.click(within(playback).getByRole('switch', { name: 'Normalize loudness' }));
    await waitFor(() => expect(audioSettings.loudnessNormalization).toBe(true));
    expect(audioSettings.equalizer?.enabled).toBe(true);
    expect(bridge.commands.map(([name]) => name)).toEqual([
      'setEqualizer',
      'setLoudnessNormalization',
    ]);
  });

  it('turns the crossfade on at a default length, moves it from 1 to 12 s and off again', async () => {
    const { bridge, audioSettings } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole<HTMLInputElement>('switch', {
      name: 'Crossfade songs',
    });
    expect(toggle.checked).toBe(false);
    expect(within(playback).queryByRole('slider', { name: 'Crossfade length' })).toBeNull();
    expect(playback.textContent).toContain('YouTube Music, SoundCloud');
    expect(playback.textContent).toContain("not to Spotify's own web player");

    await fireEvent.click(toggle);
    expect(bridge.commands).toEqual([['setCrossfade', 5]]);
    expect(audioSettings.crossfadeSecs).toBe(5);
    expect(toggle.checked).toBe(true);

    const slider = within(playback).getByRole<HTMLInputElement>('slider', {
      name: 'Crossfade length',
    });
    expect([slider.min, slider.max, slider.step]).toEqual(['1', '12', '1']);
    expect(slider.value).toBe('5');
    expect(playback.textContent).toContain('5 s');

    // Dragging shows the length at once and sends it on release.
    await fireEvent.input(slider, { target: { value: '9' } });
    expect(playback.textContent).toContain('9 s');
    expect(bridge.commands).toHaveLength(1);
    await fireEvent.change(slider, { target: { value: '9' } });
    await waitFor(() => expect(audioSettings.crossfadeSecs).toBe(9));
    expect(bridge.commands.at(-1)).toEqual(['setCrossfade', 9]);

    await fireEvent.click(toggle);
    await waitFor(() => expect(audioSettings.crossfadeSecs).toBe(0));
    expect(bridge.commands.at(-1)).toEqual(['setCrossfade', 0]);
    expect(within(playback).queryByRole('slider', { name: 'Crossfade length' })).toBeNull();

    // On again: back at the last length.
    await fireEvent.click(toggle);
    await waitFor(() => expect(audioSettings.crossfadeSecs).toBe(9));
  });

  it('keeps the crossfade as it was when Rust refuses a change', async () => {
    const { bridge, audioSettings } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole<HTMLInputElement>('switch', {
      name: 'Crossfade songs',
    });

    bridge.failCommands = 'the library is not open';
    await fireEvent.click(toggle);
    await waitFor(() => expect(audioSettings.error).toBe('the library is not open'));
    expect(audioSettings.crossfadeSecs).toBe(0);
    expect(toggle.checked).toBe(false);
  });

  it('selects an audio output device and reverts when Rust refuses', async () => {
    const { bridge, audioSettings } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const select = within(playback).getByRole<HTMLSelectElement>('combobox', {
      name: 'Audio output device',
    });
    expect(select.value).toBe('auto');

    await fireEvent.change(select, { target: { value: 'wasapi/{headphones}' } });
    expect(bridge.commands).toEqual([['setAudioDevice', 'wasapi/{headphones}']]);
    expect(audioSettings.audioDevice).toBe('wasapi/{headphones}');

    bridge.failCommands = 'device unplugged';
    await fireEvent.change(select, { target: { value: 'wasapi/{speakers}' } });
    await waitFor(() => expect(audioSettings.error).toBe('device unplugged'));
    expect(audioSettings.audioDevice).toBe('wasapi/{headphones}');
    expect(select.value).toBe('wasapi/{headphones}');
  });

  it('toggles session-only private session under Playback', async () => {
    const { bridge, library } = open();
    const playback = screen.getByRole('region', { name: 'Playback' });
    const toggle = within(playback).getByRole<HTMLInputElement>('switch', {
      name: 'Private session',
    });
    expect(toggle.checked).toBe(false);

    await fireEvent.click(toggle);
    expect(bridge.commands).toEqual([['setPrivateSession', true]]);
    expect(library.privateSession).toBe(true);
    expect(toggle.checked).toBe(true);

    await fireEvent.click(toggle);
    expect(bridge.commands).toContainEqual(['setPrivateSession', false]);
    expect(library.privateSession).toBe(false);
    expect(toggle.checked).toBe(false);
  });

  it('focuses safe Cancel and closes on Escape for Disconnect all services', async () => {
    const { accounts } = open();
    const trigger = within(accounts).getByRole('button', { name: 'Disconnect all services' });
    await fireEvent.click(trigger);

    const cancel = within(accounts).getByRole('button', { name: 'Cancel' });
    expect(document.activeElement).toBe(cancel);

    await fireEvent.keyDown(cancel, { key: 'Escape' });
    await waitFor(() =>
      expect(within(accounts).getByRole('button', { name: 'Disconnect all services' })).toBeTruthy(),
    );
    expect(document.activeElement).toBe(
      within(accounts).getByRole('button', { name: 'Disconnect all services' }),
    );
  });
});
