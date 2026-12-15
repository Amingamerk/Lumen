<script lang="ts">
  import { onMount } from 'svelte';
  import AccountControl from '../lib/components/AccountControl.svelte';
  import type { AboutStore } from '../lib/stores/about.svelte';
  import SoundcloudControl from '../lib/components/SoundcloudControl.svelte';
  import SpotifyImportControl from '../lib/components/SpotifyImportControl.svelte';
  import SpotifyPlaybackControl from '../lib/components/SpotifyPlaybackControl.svelte';
  import { describeError } from '../lib/errors';
  import { releasePointerFocus } from '../lib/focus';
  import type { AccountStore } from '../lib/stores/account.svelte';
  import type { BackupsStore } from '../lib/stores/backups.svelte';
  import type { LogsStore } from '../lib/stores/logs.svelte';
  import type { SoundcloudStore } from '../lib/stores/soundcloud.svelte';
  import type { SpotifyStore } from '../lib/stores/spotify.svelte';
  import type { SpotifyPlaybackStore } from '../lib/stores/spotifyPlayback.svelte';
  import type { TrayStore } from '../lib/stores/tray.svelte';
  import type { UpdatesStore } from '../lib/stores/updates.svelte';
  import type { YoutubeStore } from '../lib/stores/youtube.svelte';

  interface Props {
    about: AboutStore;
    account: AccountStore;
    youtube: YoutubeStore;
    soundcloud: SoundcloudStore;
    spotify: SpotifyStore;
    spotifyAccount: SpotifyPlaybackStore;
    updates: UpdatesStore;
    tray: TrayStore;
    backups: BackupsStore;
    logs: LogsStore;
  }

  let { about, account, youtube, soundcloud, spotify, spotifyAccount, updates, tray, backups, logs }: Props =
    $props();

  const uid = $props.id();
  const spotifyImportId = `${uid}-spotify-import`;
  const ytdlpId = `${uid}-ytdlp`;
  const trayId = `${uid}-tray`;
  const logsId = `${uid}-logs`;
  const diagnosticsId = `${uid}-diagnostics`;
  let disconnectAllAsking = $state(false);
  let disconnectAllBusy = $state(false);
  let disconnectAllError = $state<string | null>(null);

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

  // Asked when the page opens, so the start of the app asks nothing more.
  onMount(() => {
    void updates.connect();
    void tray.connect();
    void about.connect();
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
        <h2 id={spotifyImportId} class="text-ink-soft font-semibold">Spotify import</h2>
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
          <div role="group" aria-label="Disconnect all services?" class="flex flex-wrap gap-1.5">
            <button
              type="button"
              class="chip"
              disabled={disconnectAllBusy}
              onclick={() => {
                disconnectAllAsking = false;
                void disconnectAll();
              }}
            >
              Yes, disconnect all
            </button>
            <button
              type="button"
              class="chip"
              disabled={disconnectAllBusy}
              onclick={() => (disconnectAllAsking = false)}
            >
              Cancel
            </button>
          </div>
        {:else}
          <button
            type="button"
            class="chip"
            disabled={disconnectAllBusy}
            onclick={() => {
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

  <section class="mt-9" aria-labelledby="settings-playback">
    <h2 id="settings-playback" class="shelf-title mb-2">Playback</h2>
    <div class="setting">
      <div>
        <p id="{ytdlpId}-title" class="font-semibold">Update yt-dlp automatically</p>
        <p id="{ytdlpId}-detail" class="text-ink-faint mt-1 text-sm">
          Once a day Lumen looks for a newer yt-dlp on GitHub, checks it and uses it. The bundled
          copy stays as the fallback.
        </p>
      </div>
      <input
        type="checkbox"
        role="switch"
        class="setting-switch"
        aria-labelledby="{ytdlpId}-title"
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
        <p id="{trayId}-title" class="font-semibold">Keep playing in the tray when the window is closed</p>
        <p id="{trayId}-detail" class="text-ink-faint mt-1 text-sm">
          Closing the window leaves Lumen in the notification area, so the music goes on. Quit Lumen
          from the tray icon's menu.
        </p>
      </div>
      <input
        type="checkbox"
        role="switch"
        class="setting-switch"
        aria-labelledby="{trayId}-title"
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
          class="chip"
          disabled={backups.busy}
          onclick={() => void backups.backUpNow()}
        >
          Back up now
        </button>
        <button type="button" class="chip" onclick={() => void backups.openFolder()}>
          Open backups folder
        </button>
      </div>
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
            class="chip flex-none"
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
        class="chip flex-none"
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
          When something goes wrong Lumen writes it down in a few small files here. They hold no
          passwords or cookies.
        </p>
      </div>
      <button
        type="button"
        class="chip flex-none"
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
    max-width: 32rem;
  }

  .settings-about {
    display: grid;
    gap: 0.25rem;
    max-width: 32rem;
  }

  .setting {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1.5rem;
    max-width: 32rem;
  }

  .setting-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .setting-switch {
    flex: none;
    width: 1.125rem;
    height: 1.125rem;
    margin-top: 0.2rem;
    accent-color: var(--color-lume-hi);
    cursor: pointer;
  }

  .setting-switch:disabled {
    cursor: default;
  }
</style>
