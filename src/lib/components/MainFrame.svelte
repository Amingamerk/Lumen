<!--
  The main view: one scroller holding the sticky top bar and the page. The bar
  stays while pages change; its background fades in as the page scrolls, in the
  colour of the page's header when it has one.
-->
<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import type { Route } from '../ipc';
  import { providePageTint } from '../pageTint.svelte';

  interface Props {
    view: Route['view'] | undefined;
    /** Changes with every destination, so each one starts scrolled to the top. */
    pageKey: string | undefined;
    /** What the top bar holds. */
    topbar?: Snippet;
    children: Snippet;
  }

  let { view, pageKey, topbar, children }: Props = $props();

  /** How far the page scrolls before the bar is solid. */
  const FADE_PX = 120;

  const tint = providePageTint();
  let scroller: HTMLElement | undefined;
  let fade = $state(0);

  // Before the new page is drawn, so its lists measure from the top.
  $effect.pre(() => {
    void pageKey;
    untrack(() => {
      if (scroller) scroller.scrollTop = 0;
      fade = 0;
    });
  });
</script>

<main id="main" class="stage" tabindex="-1" data-view={view}>
  {#if view === 'home'}
    <!-- Home's header glow: the light the app is named after. -->
    <div class="beam" aria-hidden="true"></div>
  {/if}
  <div
    bind:this={scroller}
    class="scroller main-scroller"
    data-scroller
    onscroll={(event) => (fade = Math.min(1, event.currentTarget.scrollTop / FADE_PX))}
  >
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
      {#if topbar}
        <div
          class="topbar"
          data-tone={tint.current?.tone}
          style:--glow={tint.current?.glow}
          style:--ground={tint.current?.ground}
          style:--fade={fade}
        >
          {@render topbar()}
        </div>
      {/if}
      {#key pageKey}
        <div class="page-body">
          {@render children()}
        </div>
      {/key}
    </div>
  </div>
</main>
