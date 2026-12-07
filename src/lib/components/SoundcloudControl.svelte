<script lang="ts">
  import ConnectNoticeDialog from './ConnectNoticeDialog.svelte';
  import DisconnectButton from './DisconnectButton.svelte';
  import { releasePointerFocus } from '../focus';
  import type { AccountStatus, SoundcloudStatus } from '../ipc';
  import GateNotice from './GateNotice.svelte';

  interface Props {
    status: SoundcloudStatus;
    onlogin: () => void;
    ondisconnect: () => void;
    oncheck: () => void;
    onresume: () => void;
  }

  let { status, onlogin, ondisconnect, oncheck, onresume }: Props = $props();
  const titleId = $props.id();
  let asking = $state(false);

  const WORDS: Record<AccountStatus, string> = {
    connected: 'Connected',
    expired: 'Expired',
    disconnected: 'Disconnected',
  };

  const connected = $derived(status.account === 'connected');
  const word = $derived(connected && status.checking ? 'Checking' : WORDS[status.account]);
  /** Nobody is named yet, or the latest check failed, and one may go out. */
  const mayCheck = $derived(
    connected &&
      !status.checking &&
      status.gate.state === 'ready' &&
      (status.name === null || status.problem !== null),
  );
</script>

<section class="account" aria-labelledby={titleId}>
  <div class="flex items-baseline justify-between gap-3">
    <h2 id={titleId} class="text-ink-soft font-semibold">SoundCloud</h2>
    <p class="account-status" role="status" data-status={status.account}>{word}</p>
  </div>
  {#if connected && status.name !== null}
    <p class="account-note truncate" title={status.name}>Connected as {status.name}</p>
  {:else if status.account === 'expired'}
    <p class="account-note">Session expired, log in again.</p>
  {/if}
  {#if !connected}
    <p class="account-note">Sign in with email, Google, Apple or Facebook.</p>
  {/if}
  {#if status.problem}
    <p class="account-note" aria-live="polite">{status.problem}</p>
  {/if}
  <GateNotice service="SoundCloud" gate={status.gate} check={undefined} {onresume} />
  <div class="mt-2.5 flex flex-wrap gap-1.5">
    {#if !connected}
      <button
        type="button"
        class="chip"
        onclick={(event) => {
          if (status.account === 'disconnected') {
            releasePointerFocus(event);
            asking = true;
          } else {
            onlogin();
          }
        }}
      >
        {status.account === 'expired' ? 'Log in again' : 'Connect'}
      </button>
    {:else if mayCheck}
      <button type="button" class="chip" onclick={oncheck}>Check again</button>
    {/if}
    {#if status.account !== 'disconnected'}
      {#key status.account}
        <DisconnectButton {ondisconnect} />
      {/key}
    {/if}
  </div>
  {#if asking && status.account === 'disconnected'}
    <ConnectNoticeDialog
      service="soundcloud"
      onconfirm={() => {
        asking = false;
        onlogin();
      }}
      oncancel={() => (asking = false)}
    />
  {/if}
</section>
