<!--
  Services that need a new login, until Rust says they have one, then the newest
  failure any store reports, until it is closed or over.
-->
<script lang="ts">
  import WarningCircleIcon from 'phosphor-svelte/lib/WarningCircleIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { escapeCloses, useDismissals } from '../dismissed.svelte';
  import { releasePointerFocus } from '../focus';
  import IconButton from './ui/IconButton.svelte';

  /** A store that says why its last request failed. */
  interface Source {
    error: string | null;
    failedAt: number;
  }

  /** A service whose session is over, and what opens its login window. */
  interface Expired {
    service: 'YouTube Music' | 'SoundCloud' | 'Spotify playback';
    onlogin: () => void;
  }

  interface Props {
    sources: Source[];
    expired?: Expired[];
    /** Whether the app has loaded. If it has not, only a restart tries again. */
    loaded: boolean;
    ondismiss: () => void;
  }

  let { sources, expired = [], loaded, ondismiss }: Props = $props();

  /** The most recently failed source stays at the top, even for repeated messages. */
  const failed = $derived(
    [...sources]
      .filter((source) => source.error !== null)
      .sort((left, right) => right.failedAt - left.failedAt),
  );

  const message = $derived(failed[0]?.error);

  const dismissals = useDismissals();
  const closeLogin = (service: string) => dismissals.close(`login:${service}`, 'expired');
</script>

<!-- Always there, so a notice that appears is announced. -->
<div aria-live="polite">
  {#each expired.filter((e) => !dismissals.has(`login:${e.service}`, 'expired')) as { service, onlogin } (service)}
    <div class="alert items-center" {@attach escapeCloses(() => closeLogin(service))}>
      <div class="alert-message items-center">
        <WarningCircleIcon size={20} weight="fill" aria-hidden="true" />
        <p class="flex-1">{service} needs a new login.</p>
      </div>
      <button
        type="button"
        class="chip shrink-0"
        aria-label="Log in again to {service}"
        onclick={(event) => {
          releasePointerFocus(event);
          onlogin();
        }}
      >
        Log in again
      </button>
      <IconButton
        label="Dismiss the {service} login notice"
        size="sm"
        onclick={() => closeLogin(service)}
      >
        <XIcon size={16} aria-hidden="true" />
      </IconButton>
    </div>
  {/each}
</div>

{#if message}
  <div class="alert" {@attach escapeCloses(ondismiss)}>
    <!-- A new error is a new element, so it is announced again. -->
    {#key message}
      <div class="alert-message" role="alert">
        <WarningCircleIcon size={20} weight="fill" aria-hidden="true" />
        {#if loaded}
          <p>That did not work. Try again. Details: {message}</p>
        {:else}
          <p>Lumen could not load. Restart Lumen to try again. Details: {message}</p>
        {/if}
      </div>
    {/key}
    <IconButton label="Dismiss the error" size="sm" onclick={() => ondismiss()}>
      <XIcon size={16} aria-hidden="true" />
    </IconButton>
  </div>
{/if}
