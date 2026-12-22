<!--
  The ambient backdrop of Now Playing: the cached 64px thumbnail of each song, blown up
  and blurred. A new song's layer fades in over the old one, which is dropped once it is
  covered. The drift stands still while nothing plays, while the window is hidden or
  without focus, and in the mini player. The fade goes on even then.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { artUrl } from '../art';

  interface Props {
    /** The playing song's id when it has art, else `null`: nothing is painted. */
    artId: string | null;
    /** Whether the window is fullscreen: the backdrop then is pinned to the screen. */
    fullscreen?: boolean;
    /** Whether the window is the mini player. */
    mini?: boolean;
    /** Whether nothing plays. */
    resting?: boolean;
  }

  let { artId, fullscreen = false, mini = false, resting = false }: Props = $props();

  const CROSSFADE_MS = 800;
  let layers = $state<string[]>([]);
  let layerFailed = $state<string[]>([]);
  $effect(() => {
    const id = artId;
    if (!id) {
      layers = [];
      return;
    }
    untrack(() => {
      if (layers[layers.length - 1] !== id) layers = [...layers.filter((x) => x !== id), id];
    });
    const timer = setTimeout(() => {
      layers = layers.slice(-1);
      layerFailed = layerFailed.filter((x) => layers.includes(x));
    }, CROSSFADE_MS);
    return () => clearTimeout(timer);
  });

  let hidden = $state(typeof document !== 'undefined' && document.hidden);
  let blurred = $state(false);
  onMount(() => {
    const sync = () => (hidden = document.hidden);
    const blur = () => (blurred = true);
    const focus = () => (blurred = false);
    document.addEventListener('visibilitychange', sync);
    window.addEventListener('blur', blur);
    window.addEventListener('focus', focus);
    return () => {
      document.removeEventListener('visibilitychange', sync);
      window.removeEventListener('blur', blur);
      window.removeEventListener('focus', focus);
    };
  });
</script>

<div
  class="now-playing-backdrop"
  class:paused={hidden || blurred || mini || resting}
  class:crossfading={layers.length > 1}
  class:fullscreen
  aria-hidden="true"
  data-testid="now-playing-backdrop"
>
  {#each layers as id (id)}
    {#if !layerFailed.includes(id)}
      <img
        class="now-playing-backdrop-art"
        src={artUrl(id, 64)}
        alt=""
        decoding="async"
        loading="eager"
        draggable="false"
        onerror={() => (layerFailed = [...layerFailed, id])}
      />
    {/if}
  {/each}
</div>

<style>
  /* Full bleed over the stage, behind the page padding, and dark enough for any cover. */
  .now-playing-backdrop {
    position: absolute;
    z-index: -1;
    inset: -8px calc(-1 * var(--page-pad)) -40px;
    overflow: hidden;
    background: radial-gradient(
      ellipse at 30% 30%,
      color-mix(in oklab, var(--color-lume) 22%, var(--color-deck)),
      var(--color-deck) 70%
    );
    pointer-events: none;
    /* The blurred, drifting layers repaint on their own; nothing in here changes the page. */
    contain: strict;
  }

  .now-playing-backdrop.fullscreen {
    /* Pinned to the screen, so it adds no scrollable overflow to the stage. */
    position: fixed;
    inset: 0;
  }

  .now-playing-backdrop::after {
    content: '';
    position: absolute;
    inset: 0;
    background:
      radial-gradient(ellipse at 50% 45%, transparent 0%, rgb(8 7 12 / 0.55) 100%),
      rgb(8 7 12 / 0.25);
  }

  .now-playing-backdrop-art {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    transform: scale(1.35);
    filter: blur(60px) saturate(1.5) brightness(0.45);
  }

  /* A GPU layer only while a new cover fades in over the old one. */
  .now-playing-backdrop.crossfading .now-playing-backdrop-art {
    will-change: transform, opacity;
  }

  @media (prefers-reduced-motion: no-preference) {
    .now-playing-backdrop-art {
      animation:
        backdrop-in 800ms var(--ease-glide) both,
        backdrop-drift 40s ease-in-out infinite alternate;
    }

    .now-playing-backdrop.paused .now-playing-backdrop-art {
      animation-play-state: running, paused;
    }
  }

  @keyframes backdrop-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @keyframes backdrop-drift {
    from {
      transform: translate3d(-2%, -1.5%, 0) scale(1.35);
    }
    to {
      transform: translate3d(2%, 1.5%, 0) scale(1.35);
    }
  }
</style>
