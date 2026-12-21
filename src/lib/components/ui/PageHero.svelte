<!-- Tinted page header with cover art, eyebrow label, title (or custom heading) and metadata. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { placeholderArt } from '../../art';
  import CoverArt from '../CoverArt.svelte';

  interface Props {
    label: string;
    title: string;
    coverTrack: string | null;
    tint: { glow: string; ground: string } | null;
    /** Circular cover for artist headers. */
    round?: boolean;
    onpicture?: (trackId: string) => void;
    class?: string;
    /** Replaces the default `<h1>` (e.g. inline rename form on Playlist). */
    heading?: Snippet;
    /** Metadata line under the title. */
    meta?: Snippet;
  }

  let {
    label,
    title,
    coverTrack,
    tint,
    round = false,
    onpicture,
    class: className = '',
    heading,
    meta,
  }: Props = $props();
</script>

<!-- The backdrop takes the dominant colour of the cover. -->
<header
  class="hero {className}"
  data-tone={placeholderArt(title).tone}
  style:--glow={tint?.glow}
  style:--ground={tint?.ground}
>
  <div class="cover" data-round={round ? '' : undefined}>
    <CoverArt {title} trackId={coverTrack} size={300} {onpicture} />
  </div>
  <div class="min-w-0 flex-1">
    <p class="hero-label">{label}</p>
    {#if heading}
      {@render heading()}
    {:else}
      <h1
        class="page-title playlist-title"
        data-long={title.length > 22 || undefined}
        {title}
      >
        {title}
      </h1>
    {/if}
    {#if meta}
      <p class="hero-meta text-ink-soft mt-3 flex flex-wrap items-center gap-x-2 gap-y-1 tabular-nums">
        {@render meta()}
      </p>
    {/if}
  </div>
</header>

<style>
  /* The title steps down so it sits in proportion to the cover. */
  :global(.hero .playlist-title) {
    font-size: clamp(2rem, 5.5cqi, 3.75rem);
    line-height: 1.08;
  }

  :global(.hero .playlist-title[data-long]) {
    font-size: clamp(1.75rem, 4cqi, 2.75rem);
  }
</style>
