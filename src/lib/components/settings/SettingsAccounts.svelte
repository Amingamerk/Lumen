<script lang="ts">
  import { tick } from 'svelte';
  import AccountControl from '../AccountControl.svelte';
  import SoundcloudControl from '../SoundcloudControl.svelte';
  import SpotifyImportControl from '../SpotifyImportControl.svelte';
  import SpotifyPlaybackControl from '../SpotifyPlaybackControl.svelte';
  import { describeError } from '../../errors';
  import { releasePointerFocus } from '../../focus';
  import type { AccountStore } from '../../stores/account.svelte';
  import type { SoundcloudStore } from '../../stores/soundcloud.svelte';
  import type { SpotifyStore } from '../../stores/spotify.svelte';
  import type { SpotifyPlaybackStore } from '../../stores/spotifyPlayback.svelte';
  import type { YoutubeStore } from '../../stores/youtube.svelte';

  interface Props {
    account: AccountStore;
    youtube: YoutubeStore;
    soundcloud: SoundcloudStore;
    spotify: SpotifyStore;
    spotifyAccount: SpotifyPlaybackStore;
  }

  let { account, youtube, soundcloud, spotify, spotifyAccount }: Props = $props();

  const uid = $props.id();
  const spotifyImportId = `${uid}-spotify-import`;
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
</script>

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

<style>
  /* Each service is its own card; the status reads as a dot and a word. */
  .settings-accounts :global(.account) {
    margin-top: 0;
    padding: 1rem 1.25rem 1rem;
    border: 1px solid var(--color-edge);
    border-radius: var(--radius-card);
    background: color-mix(in oklab, var(--color-raise) 55%, transparent);
  }

  .settings-accounts :global(.account-status) {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
  }

  .settings-accounts :global(.account-status)::before {
    content: '';
    width: 8px;
    height: 8px;
    border-radius: 999px;
    background: var(--color-ink-faint);
  }

  .settings-accounts :global(.account-status[data-status='connected'])::before {
    background: var(--color-lume);
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--color-lume) 22%, transparent);
  }

  .settings-accounts :global(.account-status[data-status='expired'])::before {
    background: var(--color-ember);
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
