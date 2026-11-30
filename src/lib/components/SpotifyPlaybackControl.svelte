<script lang="ts">
  import type { SpotifyPlayback } from '../ipc';

  interface Props {
    status: SpotifyPlayback;
    onconnect: () => void;
    ondisconnect: () => void;
  }

  let { status, onconnect, ondisconnect }: Props = $props();
</script>

<section class="account" aria-labelledby="spotify-playback-title">
  <div class="flex items-baseline justify-between gap-3">
    <h2 id="spotify-playback-title" class="text-ink-soft font-semibold">Spotify playback</h2>
    <p
      class="account-status"
      role="status"
      data-status={status.connected ? 'connected' : 'disconnected'}
    >
      {status.connected ? 'Connected' : 'Not connected'}
    </p>
  </div>
  {#if !status.connected}
    <p class="account-note">Use a separate free Spotify account, never your main one.</p>
  {/if}
  {#if status.problem}
    <p class="account-note" aria-live="polite">{status.problem}</p>
  {/if}
  <div class="mt-2.5 flex flex-wrap gap-1.5">
    {#if status.connected}
      <button type="button" class="chip" onclick={ondisconnect}>Disconnect</button>
    {:else}
      <button type="button" class="chip" onclick={onconnect}>Connect</button>
    {/if}
  </div>
</section>
