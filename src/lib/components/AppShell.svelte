<!--
  The window: the library panel, the main view and the right panel side by side
  on one seamless surface, over the player bar. The two side panels can be resized.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { PanelsStore } from '../stores/panels.svelte';
  import PanelResizer from './PanelResizer.svelte';

  interface Props {
    panels: PanelsStore;
    left: Snippet;
    /** The main view; it takes the grid area `stage`. */
    main: Snippet;
    /** The right panel's content. Without it the main view takes the room. */
    right?: Snippet;
    /** The player bar; it takes the grid area `player`. */
    player: Snippet;
    /** Tucks the library panel away completely, as Now Playing does until it is pulled out. */
    leftHidden?: boolean;
  }

  let { panels, left, main, right, player, leftHidden = false }: Props = $props();

  /** The library panel folded into its icons: 40 px covers and their padding. */
  const RAIL = 72;
</script>

<div
  class="shell"
  data-right={right ? 'open' : undefined}
  data-left={leftHidden ? 'hidden' : undefined}
  style:--panel-left="{panels.collapsed ? RAIL : panels.widths.left}px"
  style:--panel-left-min={panels.collapsed ? `${RAIL}px` : undefined}
  style:--panel-right="{panels.widths.right}px"
>
  <div class="shell-left" inert={leftHidden}>
    {@render left()}
    {#if !panels.collapsed && !leftHidden}
      <PanelResizer
        side="left"
        label="Resize the library panel"
        width={panels.widths.left}
        onresize={(width) => panels.resize('left', width)}
        oncommit={() => void panels.commit()}
      />
    {/if}
  </div>

  {@render main()}

  {#if right}
    <div class="shell-right">
      {@render right()}
      <PanelResizer
        side="right"
        label="Resize the right panel"
        width={panels.widths.right}
        onresize={(width) => panels.resize('right', width)}
        oncommit={() => void panels.commit()}
      />
    </div>
  {/if}

  {@render player()}
</div>
