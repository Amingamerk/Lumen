<!-- Disconnect asks first: one click shows the question, a second one answers it. -->
<script lang="ts">
  import { releasePointerFocus } from '../focus';

  interface Props {
    ondisconnect: () => void;
  }

  let { ondisconnect }: Props = $props();
  let asking = $state(false);
</script>

{#if asking}
  <span class="inline-flex gap-1.5" role="group" aria-label="Disconnect this account?">
    <button
      type="button"
      class="chip"
      onclick={() => {
        asking = false;
        ondisconnect();
      }}
    >
      Yes, disconnect
    </button>
    <button
      type="button"
      class="chip"
      onclick={(event) => {
        releasePointerFocus(event);
        asking = false;
      }}
    >
      Cancel
    </button>
  </span>
{:else}
  <button
    type="button"
    class="chip"
    onclick={(event) => {
      releasePointerFocus(event);
      asking = true;
    }}
  >
    Disconnect
  </button>
{/if}
