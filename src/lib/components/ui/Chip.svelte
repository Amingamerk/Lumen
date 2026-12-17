<!--
  A filter chip. With a `name` it is one radio of a group (put the group in a
  fieldset with a legend); without one it is a button that is pressed or not.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { Attachment } from 'svelte/attachments';
  import { releasePointerFocus } from '../../focus';

  interface Props {
    selected: boolean;
    onselect: () => void;
    name?: string;
    value?: string;
    children: Snippet;
  }

  let { selected, onselect, name, value, children }: Props = $props();
  let inputEl = $state<HTMLInputElement>();
  let pointerTriggered = false;

  const dropPointerFocus: Attachment<HTMLLabelElement> = (label) => {
    const onPointerDown = () => {
      pointerTriggered = true;
    };
    const reset = () => {
      pointerTriggered = false;
    };
    const onClick = (event: MouseEvent) => {
      if (pointerTriggered || event.detail > 0) {
        pointerTriggered = false;
        inputEl?.blur();
      }
    };
    label.addEventListener('pointerdown', onPointerDown);
    label.addEventListener('pointerleave', reset);
    label.addEventListener('pointercancel', reset);
    label.addEventListener('click', onClick);
    return () => {
      label.removeEventListener('pointerdown', onPointerDown);
      label.removeEventListener('pointerleave', reset);
      label.removeEventListener('pointercancel', reset);
      label.removeEventListener('click', onClick);
    };
  };
</script>

{#if name}
  <label class="chip filter-chip" {@attach dropPointerFocus}>
    <input
      bind:this={inputEl}
      class="sr-only"
      type="radio"
      {name}
      {value}
      checked={selected}
      onchange={onselect}
      onfocus={(event) => {
        if (pointerTriggered) {
          pointerTriggered = false;
          event.currentTarget.blur();
        }
      }}
      onclick={(event) => {
        if (pointerTriggered || event.detail > 0) {
          pointerTriggered = false;
          event.currentTarget.blur();
        }
      }}
    />
    {@render children()}
  </label>
{:else}
  <button
    type="button"
    class="chip filter-chip"
    aria-pressed={selected}
    onclick={(event) => {
      releasePointerFocus(event);
      onselect();
    }}
  >
    {@render children()}
  </button>
{/if}
