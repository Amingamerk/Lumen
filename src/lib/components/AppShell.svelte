<!--
  The window: one full-width top bar, then the library panel, the main view and
  the right panel side by side on one seamless surface, over the player bar. The
  bar belongs to the window, not to a page, so it never moves, whatever is on
  show. The two side panels can be resized.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { PanelsStore } from '../stores/panels.svelte';
  import PanelResizer from './PanelResizer.svelte';

  interface Props {
    panels: PanelsStore;
    /** The window's top bar; it takes the grid area `topbar`, the full width. */
    topbar: Snippet;
    left: Snippet;
    /** The main view; it takes the grid area `stage`. */
    main: Snippet;
    /** The right panel's content. Without it the main view takes the room. */
    right?: Snippet;
    /** The player bar; it takes the grid area `player`. */
    player: Snippet;
    /** Tucks the library panel away completely, as Now Playing does until it is pulled out. */
    leftHidden?: boolean;
    /** Fullscreen Now Playing: no top bar, no panels, the stage runs under a see-through player bar. */
    immersive?: boolean;
  }

  let { panels, topbar, left, main, right, player, leftHidden = false, immersive = false }: Props = $props();
</script>

<div
  class="shell"
  data-right={right ? 'open' : undefined}
  data-left={leftHidden ? 'hidden' : undefined}
  data-immersive={immersive ? '' : undefined}
  style:--panel-left="{panels.widths.left}px"
  style:--panel-right="{panels.widths.right}px"
>
  <header class="shell-top" inert={immersive}>
    {@render topbar()}
  </header>

  <div class="shell-left" inert={leftHidden || immersive}>
    {@render left()}
    {#if !leftHidden}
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
