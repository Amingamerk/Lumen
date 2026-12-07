<!-- Where the Spotify import stands, and the buttons that start, resume or cancel it. -->
<script lang="ts">
  import { releasePointerFocus } from '../focus';
  import { formatNumber } from '../format';
  import type { SpotifyStore } from '../stores/spotify.svelte';
  import ConnectNoticeDialog from './ConnectNoticeDialog.svelte';

  interface Props {
    spotify: SpotifyStore;
  }

  let { spotify }: Props = $props();

  const status = $derived(spotify.status);
  const matching = $derived(spotify.matching);
  /** A first sign-in, with nothing of an earlier one left to go on with. */
  const fresh = $derived(
    (status?.state === 'idle' || status?.state === 'done') && !status.signInKept,
  );
  let asking = $state(false);

  /** What the button that goes on says, if there is one in this state. */
  const START = {
    idle: 'Import from Spotify',
    done: 'Import from Spotify',
    paused: 'Resume import',
    stopped: 'Try again',
    expired: 'Log in again',
    importing: null,
    coolingDown: null,
  } as const;

  const clock = (ms: number) =>
    new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
</script>

{#if spotify.error}
  <p class="account-note mt-6" role="alert">
    The Spotify import is not available. Details: {spotify.error}
  </p>
{/if}

{#if status}
  {@const start = START[status.state]}
  <div class="mt-6" role="status">
    {#if status.state === 'importing'}
      <p>
        {#if status.playlists}
          Importing playlists: {formatNumber(status.playlists.done)} of
          {formatNumber(status.playlists.total)}
        {:else if status.total === null}
          Importing your liked songs…
        {:else if status.read >= status.total}
          Reading your playlists…
        {:else}
          Importing: {formatNumber(status.read)} of {formatNumber(status.total)} songs
        {/if}
      </p>
    {:else if status.state === 'coolingDown'}
      <p>
        Spotify asked Lumen to slow down. The import goes on after {clock(status.untilMs)}.
      </p>
    {:else if status.state === 'paused'}
      <p>The import is paused because Spotify did not answer as it should.</p>
    {:else if status.state === 'stopped'}
      <p>The import stopped: {status.message}.</p>
    {:else if status.state === 'expired'}
      <p>Your Spotify sign-in expired. Log in again to go on.</p>
    {:else if status.state === 'done'}
      <p>Import finished</p>
    {/if}
  </div>

  <div class="mt-3 flex flex-wrap gap-2">
    {#if start}
      <button
        type="button"
        class="chip"
        onclick={(event) => {
          if (fresh) {
            releasePointerFocus(event);
            asking = true;
          } else {
            void spotify.start();
          }
        }}
      >
        {start}
      </button>
    {/if}
    {#if status.signInKept}
      <!-- No import is left to cancel, only the sign-in to forget. -->
      <button type="button" class="chip" onclick={() => void spotify.cancel()}>
        Forget Spotify sign-in
      </button>
    {:else if status.state !== 'idle' && status.state !== 'done'}
      <button type="button" class="chip" onclick={() => void spotify.cancel()}>
        Cancel import
      </button>
    {/if}
  </div>

  {#if matching && matching.total > 0}
    <div class="mt-6" role="status">
      <p>{formatNumber(matching.matched)} of {formatNumber(matching.total)} matched</p>
      {#if matching.state === 'coolingDown'}
        <p>Matching goes on after {clock(matching.untilMs)}.</p>
      {:else if matching.state === 'waiting'}
        <p>Matching waits: {matching.message}.</p>
      {/if}
    </div>
    {#if matching.state === 'waiting'}
      <button type="button" class="chip mt-3" onclick={() => void spotify.resumeMatching()}>
        Resume matching
      </button>
    {/if}
  {/if}
{/if}

{#if asking && fresh}
  <ConnectNoticeDialog
    service="spotify-import"
    onconfirm={() => {
      asking = false;
      void spotify.start();
    }}
    oncancel={() => (asking = false)}
  />
{/if}
