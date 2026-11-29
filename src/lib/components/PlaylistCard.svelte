<script lang="ts">
  import { countLabel } from '../format';
  import type { PlaylistSummary } from '../ipc';
  import CoverArt from './CoverArt.svelte';
  import { SOURCE_BADGES, SOURCE_NAMES } from '../sources';
  import SourceBadge from './SourceBadge.svelte';

  interface Props {
    playlist: PlaylistSummary;
    onopen: (id: string) => void;
  }

  let { playlist, onopen }: Props = $props();

  /** Rust owns the route, so the link never changes the page by itself. */
  function open(event: MouseEvent) {
    event.preventDefault();
    onopen(playlist.id);
  }
</script>

<a
  class="card"
  href="#playlist/{playlist.id}"
  draggable="false"
  title={playlist.name}
  aria-label="{playlist.name}, playlist{playlist.importedFrom
    ? ` from ${SOURCE_NAMES[playlist.importedFrom]}`
    : ''}, {countLabel(playlist.trackCount, 'track', 'tracks')}"
  onclick={open}
>
  <CoverArt title={playlist.name} trackId={playlist.coverTrack} size={300} />
  <span class="card-title">{playlist.name}</span>
  <span class="card-meta">
    <span class="min-w-0 truncate">{countLabel(playlist.trackCount, 'track', 'tracks')}</span>
    {#if playlist.importedFrom}
      <SourceBadge source={playlist.importedFrom} badge={SOURCE_BADGES[playlist.importedFrom]} />
    {/if}
  </span>
</a>
