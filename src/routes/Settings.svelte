<script lang="ts">
  import { onMount } from 'svelte';
  import SettingsAbout from '../lib/components/settings/SettingsAbout.svelte';
  import SettingsAccounts from '../lib/components/settings/SettingsAccounts.svelte';
  import SettingsPlayback from '../lib/components/settings/SettingsPlayback.svelte';
  import SettingsPlaylists from '../lib/components/settings/SettingsPlaylists.svelte';
  import type { AboutStore } from '../lib/stores/about.svelte';
  import type { AccountStore } from '../lib/stores/account.svelte';
  import type { AudioSettingsStore } from '../lib/stores/audioSettings.svelte';
  import type { BackupsStore } from '../lib/stores/backups.svelte';
  import type { LogsStore } from '../lib/stores/logs.svelte';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import type { SoundcloudStore } from '../lib/stores/soundcloud.svelte';
  import type { SpotifyStore } from '../lib/stores/spotify.svelte';
  import type { SpotifyPlaybackStore } from '../lib/stores/spotifyPlayback.svelte';
  import type { TrayStore } from '../lib/stores/tray.svelte';
  import type { UpdatesStore } from '../lib/stores/updates.svelte';
  import type { YoutubeStore } from '../lib/stores/youtube.svelte';

  interface Props {
    about: AboutStore;
    account: AccountStore;
    audioSettings: AudioSettingsStore;
    youtube: YoutubeStore;
    soundcloud: SoundcloudStore;
    spotify: SpotifyStore;
    spotifyAccount: SpotifyPlaybackStore;
    updates: UpdatesStore;
    tray: TrayStore;
    backups: BackupsStore;
    logs: LogsStore;
    privateSession?: boolean;
    onprivatesession?: (enabled: boolean) => void | Promise<void>;
    playlists: PlaylistsStore;
  }

  let {
    about,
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
    privateSession = false,
    onprivatesession,
    playlists,
  }: Props = $props();

  // Asked when the page opens, so the start of the app asks nothing more.
  onMount(() => {
    void updates.connect();
    void tray.connect();
    void about.connect();
    void audioSettings.refreshDevices();
    void playlists.loadManaged();
    return () => about.dispose();
  });
</script>

<div class="page">
  <h1 class="page-title">Settings</h1>

  <SettingsAccounts {account} {youtube} {soundcloud} {spotify} {spotifyAccount} />

  <SettingsPlayback {audioSettings} {updates} {tray} {privateSession} {onprivatesession} />

  <section class="mt-9" aria-labelledby="settings-backups">
    <h2 id="settings-backups" class="shelf-title mb-2">Library backups</h2>
    <div class="settings-card settings-accounts">
      <p class="text-ink-faint text-sm">
        Lumen copies your library (likes, playlists, imports and history) once a day and before it
        updates the library format, and keeps the newest seven. To restore one, close Lumen and copy
        a backup over <code>library.db</code> in <code>%LOCALAPPDATA%\dev.lumen.player</code>.
      </p>
      <div class="setting-actions">
        <button
          type="button"
          class="btn btn-secondary btn-md"
          disabled={backups.busy}
          onclick={() => void backups.backUpNow()}
        >
          Back up now
        </button>
        <button
          type="button"
          class="btn btn-secondary btn-md"
          onclick={() => void backups.openFolder()}
        >
          Open backups folder
        </button>
      </div>
    </div>
  </section>

  <SettingsPlaylists {playlists} />

  <SettingsAbout {about} {logs} />
</div>

<style>
  /* A section's rows, framed in one subtle card. */
  :global(.settings-card) {
    max-width: 40rem;
    padding: 1rem 1.25rem;
    border: 1px solid var(--color-edge);
    border-radius: var(--radius-card);
    background: color-mix(in oklab, var(--color-raise) 55%, transparent);
  }

  :global(.settings-card > .setting:first-child) {
    padding-top: 0;
  }

  :global(.settings-card > .setting:last-child) {
    padding-bottom: 0;
  }

  .settings-accounts {
    display: grid;
    gap: 0.75rem;
    max-width: 40rem;
  }

  .setting-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    padding-top: 0.25rem;
  }
</style>
