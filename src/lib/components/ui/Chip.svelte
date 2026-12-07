<!--
  A filter chip. With a `name` it is one radio of a group (put the group in a
  fieldset with a legend); without one it is a button that is pressed or not.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { releasePointerFocus } from '../../focus';

  interface Props {
    selected: boolean;
    onselect: () => void;
    name?: string;
    value?: string;
    children: Snippet;
  }

  let { selected, onselect, name, value, children }: Props = $props();
</script>

{#if name}
  <label class="chip filter-chip">
    <input class="sr-only" type="radio" {name} {value} checked={selected} onchange={onselect} />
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
