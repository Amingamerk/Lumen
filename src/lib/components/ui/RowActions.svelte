<!--
  A track row's buttons. They show while the row (marked `data-track-row`) is
  hovered or holds the focus; one that is pressed, such as a liked heart, stays.
  Hidden ones are still reached with Tab.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  let { children }: { children: Snippet } = $props();
</script>

<span class="row-actions">{@render children()}</span>
