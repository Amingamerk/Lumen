<!--
  The main view: one scroller holding the page, under the window's top bar. A
  page with a coloured header washes it down from the top edge.
-->
<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import type { Route } from '../ipc';
  import { providePageTint } from '../pageTint.svelte';

  interface Props {
    view: Route['view'] | undefined;
    /** Changes with every destination, so each one starts scrolled to the top. */
    pageKey: string | undefined;
    children: Snippet;
  }

  let { view, pageKey, children }: Props = $props();

  const tint = providePageTint();
  let scroller: HTMLElement | undefined;

  // Before the new page is drawn, so its lists measure from the top.
  $effect.pre(() => {
    void pageKey;
    untrack(() => {
      if (scroller) scroller.scrollTop = 0;
    });
  });
</script>

<main id="main" class="stage" tabindex="-1" data-view={view}>
  {#if view === 'home' || view === 'discover' || view === 'library'}
    <!-- The light the app is named after; one element, so it glides between pages. -->
    <div class="beam" aria-hidden="true"></div>
  {/if}
  <div bind:this={scroller} class="scroller main-scroller" data-scroller>
    <div class="page-column">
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
