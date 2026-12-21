<script lang="ts">
  import { onMount, tick } from 'svelte';
  import AccountControl from '../lib/components/AccountControl.svelte';
  import type { AboutStore } from '../lib/stores/about.svelte';
  import SoundcloudControl from '../lib/components/SoundcloudControl.svelte';
  import SpotifyImportControl from '../lib/components/SpotifyImportControl.svelte';
  import SpotifyPlaybackControl from '../lib/components/SpotifyPlaybackControl.svelte';
  import { describeError } from '../lib/errors';
  import { releasePointerFocus } from '../lib/focus';
  import type { AccountStore } from '../lib/stores/account.svelte';
  import type { AudioSettingsStore } from '../lib/stores/audioSettings.svelte';
  import type { BackupsStore } from '../lib/stores/backups.svelte';
  import type { LogsStore } from '../lib/stores/logs.svelte';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import { SOURCE_NAMES } from '../lib/sources';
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

  const uid = $props.id();
  const spotifyImportId = `${uid}-spotify-import`;
  const loudnessId = `${uid}-loudness`;
  const audioDeviceId = `${uid}-audio-device`;
  const privateSessionId = `${uid}-private-session`;
  const ytdlpId = `${uid}-ytdlp`;
  const libraryUpdateId = `${uid}-library-update`;
  const trayId = `${uid}-tray`;
  const logsId = `${uid}-logs`;
  const diagnosticsId = `${uid}-diagnostics`;
  const hiddenId = `${uid}-hidden`;
  const ignoredId = `${uid}-ignored`;
  let disconnectAllAsking = $state(false);
  let disconnectAllBusy = $state(false);
  let disconnectAllError = $state<string | null>(null);
  let cancelDisconnectAllButton = $state<HTMLButtonElement>();
  let disconnectAllButton = $state<HTMLButtonElement>();

  $effect(() => {
    if (disconnectAllAsking) cancelDisconnectAllButton?.focus();
  });

  async function closeDisconnectAll(refocus: boolean) {
    disconnectAllAsking = false;
    if (refocus) {
      await tick();
      disconnectAllButton?.focus();
    }
  }

  async function disconnectAll() {
    disconnectAllBusy = true;
    disconnectAllError = null;
    try {
      const failures = await account.disconnectAllServices();
      if (failures.length > 0) {
        disconnectAllError = failures
          .map(({ service, message }) => `${service}: ${message}`)
          .join('; ');
      }
    } catch (error) {
      disconnectAllError = describeError(error);
    } finally {
      disconnectAllBusy = false;
    }
  }

  const deviceOptions = $derived.by(() => {
    const list =
      audioSettings.audioDevices.length > 0
        ? audioSettings.audioDevices
        : [{ name: 'auto', description: 'Autoselect device' }];
    const current = audioSettings.audioDevice;
    if (current && !list.some((device) => device.name === current)) {
      return [...list, { name: current, description: current }];
    }
    return list;
  });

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

  <section class="mt-9" aria-labelledby="settings-accounts">
    <h2 id="settings-accounts" class="shelf-title mb-2">Accounts</h2>
    <div class="settings-accounts">
      {#if account.status}
        <AccountControl
          status={account.status}
          youtube={youtube.status}
          onsignin={() => void account.signIn()}
          ondisconnect={() => void account.disconnect()}
          onresume={() => void youtube.resume()}
        />
      {/if}
      {#if soundcloud.status}
        <SoundcloudControl
          status={soundcloud.status}
          onlogin={() => void soundcloud.logIn()}
          ondisconnect={() => void soundcloud.disconnect()}
          oncheck={() => void soundcloud.check()}
          onresume={() => void soundcloud.resume()}
        />
      {/if}
      <section class="account" aria-labelledby={spotifyImportId}>
        <h3 id={spotifyImportId} class="text-ink-soft font-semibold">Spotify import</h3>
        <SpotifyImportControl {spotify} />
      </section>
      {#if spotifyAccount.status}
        <SpotifyPlaybackControl
          status={spotifyAccount.status}
          webPlayback={spotifyAccount.webPlayback}
          onwebplayback={(enabled) => spotifyAccount.setWebPlayback(enabled)}
          onconnect={() => void spotifyAccount.logIn()}
          ondisconnect={() => void spotifyAccount.disconnect()}
        />
      {/if}
      <div class="setting-actions">
        {#if disconnectAllAsking}
          <!-- The group listens for Escape and focus leaving; its buttons take the keys. -->
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <div
            role="group"
            aria-label="Disconnect all services?"
            class="flex flex-wrap gap-1.5"
            onkeydown={(event) => {
              if (event.key === 'Escape') void closeDisconnectAll(true);
            }}
            onfocusout={(event) => {
              if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
                disconnectAllAsking = false;
              }
            }}
          >
            <button
              type="button"
              class="btn btn-danger btn-md"
              disabled={disconnectAllBusy}
              onclick={() => {
                disconnectAllAsking = false;
                void disconnectAll();
              }}
            >
              Yes, disconnect all
            </button>
            <button
              bind:this={cancelDisconnectAllButton}
              type="button"
              class="btn btn-secondary btn-md"
              disabled={disconnectAllBusy}
              onclick={(event) => {
                releasePointerFocus(event);
                void closeDisconnectAll(event.detail === 0);
              }}
            >
              Cancel
            </button>
          </div>
        {:else}
          <button
            bind:this={disconnectAllButton}
            type="button"
            class="btn btn-danger btn-md"
            disabled={disconnectAllBusy}
            onclick={(event) => {
              releasePointerFocus(event);
              disconnectAllError = null;
              disconnectAllAsking = true;
            }}
          >
            Disconnect all services
          </button>
        {/if}
      </div>
      {#if disconnectAllError}
        <p class="text-sm" role="alert">Could not disconnect every service: {disconnectAllError}</p>
      {/if}
    </div>
  </section>

  <section class="mt-9" aria-labelledby="settings-library-updates">
    <h2 id="settings-library-updates" class="shelf-title mb-2">Library updates</h2>
    <div class="setting">
      <div>
        <label for="{libraryUpdateId}-switch" class="setting-label font-semibold">
          Update library in the background
        </label>
        <p id="{libraryUpdateId}-detail" class="text-ink-faint mt-1 text-sm">
          Every few hours Lumen adds new liked songs and playlists from your imported services, one
          at a time. Nothing is removed. Existing playlists are only re-read when you pull new songs
          on their page. Spotify is skipped unless signed in.
        </p>
      </div>
      <input
        id="{libraryUpdateId}-switch"
        type="checkbox"
        role="switch"
        class="setting-switch"
        aria-describedby="{libraryUpdateId}-detail"
        checked={updates.libraryAutoUpdate ?? true}
        disabled={updates.libraryAutoUpdate === null}
        onchange={async (event) => {
          const toggle = event.currentTarget;
          await updates.setLibraryAutoUpdate(toggle.checked);
          // A refused change leaves the store as it was; the box follows it.
          toggle.checked = updates.libraryAutoUpdate ?? true;
        }}
      />
    </div>
  </section>

  <section class="mt-9" aria-labelledby="settings-playback">
    <h2 id="settings-playback" class="shelf-title mb-2">Playback</h2>
    <div class="setting">
      <div>
        <label for="{loudnessId}-switch" class="setting-label font-semibold">
          Normalize loudness
        </label>
        <p id="{loudnessId}-detail" class="text-ink-faint mt-1 text-sm">
          Evens out loudness across tracks. Applies to YouTube Music and SoundCloud playback via
          libmpv.
        </p>
      </div>
      <input
        id="{loudnessId}-switch"
        type="checkbox"
        role="switch"
        class="setting-switch"
        aria-describedby="{loudnessId}-detail"
        checked={audioSettings.loudnessNormalization ?? false}
        disabled={audioSettings.loudnessNormalization === null}
        onchange={async (event) => {
          const toggle = event.currentTarget;
          await audioSettings.setLoudnessNormalization(toggle.checked);
          // A refused change leaves the store as it was; the box follows it.
          toggle.checked = audioSettings.loudnessNormalization ?? false;
        }}
      />
    </div>
    <div class="setting">
      <div>
        <label for="{audioDeviceId}-select" class="setting-label font-semibold">
          Audio output device
        </label>
        <p id="{audioDeviceId}-detail" class="text-ink-faint mt-1 text-sm">
          Choose where YouTube Music and SoundCloud audio plays via libmpv. Falls back to the
          system default if the saved device is unplugged.
        </p>
      </div>
      <select
        id="{audioDeviceId}-select"
        class="setting-select"
        aria-describedby="{audioDeviceId}-detail"
        value={audioSettings.audioDevice ?? 'auto'}
        disabled={audioSettings.audioDevice === null}
        onchange={async (event) => {
          const select = event.currentTarget;
          await audioSettings.setAudioDevice(select.value);
          // A refused change leaves the store as it was; the selector follows it.
          select.value = audioSettings.audioDevice ?? 'auto';
        }}
      >
        {#each deviceOptions as device (device.name)}
          <option value={device.name}>{device.description}</option>
        {/each}
      </select>
    </div>
    <div class="setting">
      <div>
        <label for="{privateSessionId}-switch" class="setting-label font-semibold">
          Private session
        </label>
        <p id="{privateSessionId}-detail" class="text-ink-faint mt-1 text-sm">
          Pause play history recording for this session so background or sleep listening does not
          affect recommendations or stats. Resets when Lumen restarts.
        </p>
      </div>
      <input
        id="{privateSessionId}-switch"
        type="checkbox"
        role="switch"
        class="setting-switch"
        aria-describedby="{privateSessionId}-detail"
        checked={privateSession}
        disabled={!onprivatesession}
        onchange={async (event) => {
          const toggle = event.currentTarget;
          await onprivatesession?.(toggle.checked);
          toggle.checked = privateSession;
        }}
      />
    </div>
    <div class="setting">
      <div>
        <label for="{ytdlpId}-switch" class="setting-label font-semibold">
          Update yt-dlp automatically
        </label>
        <p id="{ytdlpId}-detail" class="text-ink-faint mt-1 text-sm">
          Once a day Lumen looks for a newer yt-dlp on GitHub, checks it and uses it. The bundled
          copy stays as the fallback.
        </p>
      </div>
      <input
        id="{ytdlpId}-switch"
        type="checkbox"
        role="switch"
        class="setting-switch"
        aria-describedby="{ytdlpId}-detail"
        checked={updates.ytdlpAutoUpdate ?? true}
        disabled={updates.ytdlpAutoUpdate === null}
        onchange={async (event) => {
          const toggle = event.currentTarget;
          await updates.setYtdlpAutoUpdate(toggle.checked);
          // A refused change leaves the store as it was; the box follows it.
          toggle.checked = updates.ytdlpAutoUpdate ?? true;
        }}
      />
    </div>
    <div class="setting">
      <div>
        <label for="{trayId}-switch" class="setting-label font-semibold">
          Keep playing in the tray when the window is closed
        </label>
        <p id="{trayId}-detail" class="text-ink-faint mt-1 text-sm">
          Closing the window leaves Lumen in the notification area, so the music goes on. Quit Lumen
          from the tray icon's menu.
        </p>
      </div>
      <input
        id="{trayId}-switch"
        type="checkbox"
        role="switch"
        class="setting-switch"
        aria-describedby="{trayId}-detail"
        checked={tray.closeToTray ?? true}
        disabled={tray.closeToTray === null}
        onchange={async (event) => {
          const toggle = event.currentTarget;
          await tray.setCloseToTray(toggle.checked);
          // A refused change leaves the store as it was; the box follows it.
          toggle.checked = tray.closeToTray ?? true;
        }}
      />
    </div>
  </section>

  <section class="mt-9" aria-labelledby="settings-backups">
    <h2 id="settings-backups" class="shelf-title mb-2">Library backups</h2>
    <div class="settings-accounts">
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
        <button type="button" class="btn btn-secondary btn-md" onclick={() => void backups.openFolder()}>
          Open backups folder
        </button>
      </div>
    </div>
  </section>

  <section class="mt-9" aria-labelledby="settings-playlists">
    <h2 id="settings-playlists" class="shelf-title mb-2">Playlists</h2>
    <div class="settings-accounts">
      <p class="text-ink-faint text-sm">
        Playlists you hide or delete stay that way when Lumen updates your library. Everything here
        stays inside Lumen: nothing changes on Spotify, SoundCloud or YouTube Music.
      </p>
      <div>
        <h3 id="{hiddenId}-title" class="text-ink-soft font-semibold">Hidden playlists</h3>
        {#if playlists.hidden?.length}
          <ul class="restore-list" aria-labelledby="{hiddenId}-title">
            {#each playlists.hidden as playlist (playlist.id)}
              <li class="setting">
                <span class="min-w-0 truncate" title={playlist.name}>{playlist.name}</span>
                <button
                  type="button"
                  class="btn btn-secondary btn-md flex-none"
                  aria-label="Show {playlist.name} again"
                  onclick={(event) => {
                    releasePointerFocus(event);
                    void playlists.setHidden(playlist.id, false);
                  }}
                >
                  Unhide
                </button>
              </li>
            {/each}
          </ul>
        {:else if playlists.hidden}
          <p class="text-ink-faint mt-1 text-sm">No playlists are hidden.</p>
        {/if}
      </div>
      <div>
        <h3 id="{ignoredId}-title" class="text-ink-soft font-semibold">Deleted imported playlists</h3>
        {#if playlists.ignored?.length}
          <ul class="restore-list" aria-labelledby="{ignoredId}-title">
            {#each playlists.ignored as item (`${item.kind}-${item.remoteId}`)}
              <li class="setting">
                <span class="min-w-0 truncate" title={item.name}>
                  {item.name}
                  <span class="text-ink-faint text-sm">· {SOURCE_NAMES[item.kind]}</span>
                </span>
                <button
                  type="button"
                  class="btn btn-secondary btn-md flex-none"
                  aria-label="Import {item.name} again"
                  onclick={(event) => {
                    releasePointerFocus(event);
                    void playlists.restoreIgnored(item);
                  }}
                >
                  Restore
                </button>
              </li>
            {/each}
          </ul>
          <p class="text-ink-faint mt-1 text-sm">
            A restored playlist comes back the next time you update your library.
          </p>
        {:else if playlists.ignored}
          <p class="text-ink-faint mt-1 text-sm">No imported playlists were deleted.</p>
        {/if}
      </div>
      {#if playlists.error}<p class="text-sm" role="alert">{playlists.error}</p>{/if}
    </div>
  </section>

  <section class="mt-9" aria-labelledby="settings-about">
    <h2 id="settings-about" class="shelf-title mb-2">About</h2>
    {#if about.info}
      <div class="settings-about text-ink-faint text-sm" aria-label="Versions">
        <p>Lumen {about.info.lumenVersion}</p>
        <p>yt-dlp {about.info.ytdlpVersion} ({about.info.ytdlpSource})</p>
        {#if about.info.denoVersion}<p>Deno {about.info.denoVersion}</p>{/if}
      </div>
      {#if about.info.ytdlpUpdateRejected}
        <p class="mt-2 text-ink-faint text-sm" role="status">
          An updated yt-dlp was rejected after repeated playback failures; the bundled version is in use.
        </p>
      {/if}
      {#if about.info.licensesAvailable}
        <div class="setting mt-4">
          <div>
            <p class="font-semibold">Third-party licences</p>
            <p class="text-ink-faint mt-1 text-sm">Notices for bundled third-party software.</p>
          </div>
          <button
            type="button"
            class="btn btn-secondary btn-md flex-none"
            onclick={(event) => {
              releasePointerFocus(event);
              void about.openLicensesFolder();
            }}
          >
            Open licences folder
          </button>
        </div>
      {/if}
    {/if}
    {#if about.error}<p class="mt-2 text-sm" role="alert">{about.error}</p>{/if}
    <div class="setting mt-4">
      <div>
        <p class="font-semibold">Diagnostics</p>
        <p id="{diagnosticsId}-detail" class="text-ink-faint mt-1 text-sm">
          Versions, service states and the end of the log, to paste into a bug report.
        </p>
        <p class="mt-1 text-sm" role="status">{about.copied ? 'Copied' : ''}</p>
      </div>
      <button
        type="button"
        class="btn btn-secondary btn-md flex-none"
        aria-describedby="{diagnosticsId}-detail"
        onclick={(event) => {
          releasePointerFocus(event);
          void about.copyDiagnostics();
        }}
      >
        Copy diagnostics
      </button>
    </div>
    <div class="setting mt-4">
      <div>
        <p id="{logsId}-title" class="font-semibold">Logs</p>
        <p id="{logsId}-detail" class="text-ink-faint mt-1 text-sm">
          Local error logs. Contains no passwords or cookies.
        </p>
      </div>
      <button
        type="button"
        class="btn btn-secondary btn-md flex-none"
        aria-describedby="{logsId}-detail"
        onclick={(event) => {
          releasePointerFocus(event);
          void logs.openFolder();
        }}
      >
        Open logs folder
      </button>
    </div>
  </section>
</div>

<style>
  .settings-accounts {
    display: grid;
    gap: 0.75rem;
    max-width: 40rem;
  }

  .settings-about {
    display: grid;
    gap: 0.25rem;
    max-width: 40rem;
  }

  .setting {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1.5rem;
    max-width: 40rem;
    padding-block: 0.75rem;
  }

  .setting + .setting {
    border-top: 1px solid var(--color-edge);
  }

  .restore-list {
    max-width: 40rem;
  }

  .setting-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    padding-top: 0.25rem;
  }
</style>
