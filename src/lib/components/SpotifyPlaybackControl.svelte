<script lang="ts">
  import ConnectNoticeDialog from './ConnectNoticeDialog.svelte';
  import DisconnectButton from './DisconnectButton.svelte';
  import { releasePointerFocus } from '../focus';
  import { formatClock } from '../format';
  import type { SpotifyPlayback } from '../ipc';

  interface Props {
    status: SpotifyPlayback;
    /** The web player switch; `null` while it is not known. */
    webPlayback: boolean | null;
    onwebplayback: (enabled: boolean) => Promise<void>;
    onconnect: () => void;
    ondisconnect: () => void;
  }

  let { status, webPlayback, onwebplayback, onconnect, ondisconnect }: Props = $props();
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
    <h3 id={titleId} class="text-ink-soft font-semibold">Spotify playback</h3>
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
  <div class="mt-2.5 flex items-start justify-between gap-3">
    <div>
      <label for="{titleId}-switch" class="setting-label">
        Play Spotify songs through Spotify's web player
      </label>
      <p id="{titleId}-detail" class="account-note">
        It uses the separate playback account, which Spotify may ban. Off, songs play from their
        YouTube Music or SoundCloud match only.
      </p>
    </div>
    <input
      id="{titleId}-switch"
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby="{titleId}-detail"
      checked={webPlayback ?? true}
      disabled={webPlayback === null}
      onchange={async (event) => {
        const toggle = event.currentTarget;
        await onwebplayback(toggle.checked);
        // A refused change leaves the store as it was; the box follows it.
        toggle.checked = webPlayback ?? true;
      }}
    />
  </div>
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
