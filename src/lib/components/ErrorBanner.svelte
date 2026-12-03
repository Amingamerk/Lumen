<!-- The newest failure any store reports, until it is closed or over. -->
<script lang="ts">
  import WarningCircleIcon from 'phosphor-svelte/lib/WarningCircleIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { releasePointerFocus } from '../focus';

  /** A store that says why its last request failed. */
  interface Source {
    error: string | null;
    failedAt: number;
  }

  interface Props {
    sources: Source[];
    /** Whether the app has loaded. If it has not, only a restart tries again. */
    loaded: boolean;
    ondismiss: () => void;
  }

  let { sources, loaded, ondismiss }: Props = $props();

  /** The most recently failed source stays at the top, even for repeated messages. */
  const failed = $derived(
    [...sources]
      .filter((source) => source.error !== null)
      .sort((left, right) => right.failedAt - left.failedAt),
  );

  const message = $derived(failed[0]?.error);
</script>

{#if message}
  <div class="alert">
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
    <button
      type="button"
      class="step"
      aria-label="Dismiss the error"
      onclick={(event) => {
        releasePointerFocus(event);
        ondismiss();
      }}
    >
      <XIcon size={16} aria-hidden="true" />
    </button>
  </div>
{/if}
