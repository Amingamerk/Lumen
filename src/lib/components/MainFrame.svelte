<!--
  The main view: one scroller holding the page, under the window's top bar. A
  page with a coloured header washes it down from the top edge.
-->
<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import type { Route } from '../ipc';
  import { providePageMemory } from '../pageMemory';
  import { providePageTint } from '../pageTint.svelte';
  import { restoreScroll } from '../restoreScroll';

  interface Props {
    view: Route['view'] | undefined;
    /** Changes with every destination, so each one is built anew. */
    pageKey: string | undefined;
    /**
     * The history entry on show, as Rust names it. A new one starts scrolled to
     * the top; one gone back to is where it was left.
     */
    entry: number | undefined;
    /** Whether there is a place to go forward to. */
    ahead?: boolean;
    /** Something such as Now Playing hides the page for now. */
    covered?: boolean;
    children: Snippet;
  }

  let { view, pageKey, entry, ahead = false, covered = false, children }: Props = $props();

  const tint = providePageTint();
  const memory = providePageMemory(() => entry);
  let scroller: HTMLElement | undefined;
  let column: HTMLElement | undefined;

  let shownEntry = untrack(() => entry);
  let wasCovered = untrack(() => covered);
  /** Gives up the restoring under way. */
  let giveUp: (() => void) | null = null;

  function restore() {
    const top = memory.get(shownEntry)?.scroll;
    if (!top || !scroller || !column) return;
    giveUp = restoreScroll(scroller, column, top, () => (giveUp = null));
  }

  // Before the new page is drawn: the old one is still there to be measured,
  // and the new one's lists measure from the top.
  $effect.pre(() => {
    const next = entry;
    const hidden = covered;
    untrack(() => {
      if (!scroller || (next === shownEntry && hidden === wasCovered)) return;
      // A page still being restored keeps the place it was on its way to.
      if (!wasCovered && !giveUp) memory.keep(shownEntry, { scroll: scroller.scrollTop });
      giveUp?.();
      const moved = next !== shownEntry;
      memory.show(shownEntry, next, ahead);
      shownEntry = next;
      wasCovered = hidden;
      if (moved) scroller.scrollTop = 0;
      if (!hidden) restore();
    });
  });

  $effect(() => () => giveUp?.());
</script>

<main id="main" class="stage" tabindex="-1" data-view={view}>
  {#if view === 'home' || view === 'discover' || view === 'library'}
    <!-- The light the app is named after; one element, so it glides between pages. -->
    <div class="beam" aria-hidden="true"></div>
  {/if}
  <div bind:this={scroller} class="scroller main-scroller" data-scroller>
    <div bind:this={column} class="page-column">
      {#if tint.current}
        <div
          class="page-wash"
          aria-hidden="true"
          data-tone={tint.current.tone}
          style:--glow={tint.current.glow}
          style:--ground={tint.current.ground}
        ></div>
      {/if}
      {#key pageKey}
        <div class="page-body">
          {@render children()}
        </div>
      {/key}
    </div>
  </div>
</main>
