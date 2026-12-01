<!-- Disconnect asks first: one click shows the question, a second one answers it. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { releasePointerFocus } from '../focus';

  interface Props {
    ondisconnect: () => void;
  }

  let { ondisconnect }: Props = $props();
  let asking = $state(false);
  let cancelButton = $state<HTMLButtonElement>();
  let disconnectButton = $state<HTMLButtonElement>();

  // The swap removes the focused button, so focus follows it: to the safe choice
  // when the question opens, back to Disconnect when it closes by keyboard.
  $effect(() => {
    if (asking) cancelButton?.focus();
  });

  async function close(refocus: boolean) {
    asking = false;
    if (refocus) {
      await tick();
      disconnectButton?.focus();
    }
  }
</script>

{#if asking}
  <!-- The group only listens for Escape and focus leaving; its buttons take the keys. -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <span
    class="inline-flex gap-1.5"
    role="group"
    aria-label="Disconnect this account?"
    onkeydown={(event) => {
      if (event.key === 'Escape') void close(true);
    }}
    onfocusout={(event) => {
      if (!event.currentTarget.contains(event.relatedTarget as Node | null)) asking = false;
    }}
  >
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
      bind:this={cancelButton}
      onclick={(event) => {
        releasePointerFocus(event);
        void close(event.detail === 0);
      }}
    >
      Cancel
    </button>
  </span>
{:else}
  <button
    type="button"
    class="chip"
    bind:this={disconnectButton}
    onclick={(event) => {
      releasePointerFocus(event);
      asking = true;
    }}
  >
    Disconnect
  </button>
{/if}
