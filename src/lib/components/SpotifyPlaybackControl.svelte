<script lang="ts">
  import ConnectNoticeDialog from './ConnectNoticeDialog.svelte';
  import DisconnectButton from './DisconnectButton.svelte';
  import { releasePointerFocus } from '../focus';
  import { formatClock } from '../format';
  import type { SpotifyPlayback } from '../ipc';

  interface Props {
    status: SpotifyPlayback;
    onconnect: () => void;
    ondisconnect: () => void;
  }

  let { status, onconnect, ondisconnect }: Props = $props();
  const titleId = $props.id();
  let asking = $state(false);

  const pause = $derived.by(() => {
    const paused = status.connected ? status.paused : null;
    switch (paused?.kind) {
      case 'until':
        return `Spotify playback paused until ${formatClock(paused.untilMs)}`;
      case 'login':
        return 'Spotify playback is paused. Log in again to use it.';
      case 'history':
        return 'Spotify playback is off: Lumen cannot keep its pacing history.';
      default:
        return null;
    }
  });
</script>

<section class="account" aria-labelledby={titleId}>
  <div class="flex items-baseline justify-between gap-3">
    <h2 id={titleId} class="text-ink-soft font-semibold">Spotify playback</h2>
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
  {#if pause}
    <p class="account-note" aria-live="polite">{pause}</p>
  {/if}
  <div class="mt-2.5 flex flex-wrap gap-1.5">
    {#if status.connected}
      {#if status.paused?.kind === 'login'}
        <button type="button" class="chip" onclick={onconnect}>Log in again</button>
      {/if}
      <DisconnectButton {ondisconnect} />
    {:else}
      <button
        type="button"
        class="chip"
        onclick={(event) => {
          releasePointerFocus(event);
          asking = true;
        }}
      >
        Connect
      </button>
    {/if}
  </div>
  {#if asking && !status.connected}
    <ConnectNoticeDialog
      service="spotify-playback"
      onconfirm={() => {
        asking = false;
        onconnect();
      }}
      oncancel={() => (asking = false)}
    />
  {/if}
</section>
