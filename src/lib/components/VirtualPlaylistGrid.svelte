<script lang="ts">
  import type { PlaylistSummary } from '../ipc';
  import PlaylistCard from './PlaylistCard.svelte';
  import VirtualRows from './VirtualRows.svelte';

  interface Props {
    playlists: PlaylistSummary[];
    labelledby: string;
    onopen: (id: string) => void;
  }

  let { playlists, labelledby, onopen }: Props = $props();

  const MIN_CARD_WIDTH = 168;
  const COLUMN_GAP = 8;

  let viewport = $state<HTMLElement>();
  let columns = $state(1);
  let rowHeight = $state(MIN_CARD_WIDTH + 62);

  $effect(() => {
    const element = viewport;
    if (!element) return;

    const measure = () => {
      // card-grid extends 8px on either side to align its covers with the section.
      const width = element.clientWidth + 16;
      const nextColumns = Math.max(
        1,
        Math.floor((width + COLUMN_GAP) / (MIN_CARD_WIDTH + COLUMN_GAP)),
      );
      const cardWidth = (width - (nextColumns - 1) * COLUMN_GAP) / nextColumns;
      columns = nextColumns;
      // Artwork is square; the remaining height is the title, track count, padding and row gap.
      rowHeight = Math.ceil(cardWidth + 62);
    };

    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  });

</script>

<div class="playlist-grid-viewport" bind:this={viewport}>
  <VirtualRows
    items={playlists}
    {rowHeight}
    {columns}
    columnGap={COLUMN_GAP}
    {labelledby}
    key={(playlist) => playlist.id}
    class="card-grid"
    rowClass="playlist-grid-item"
  >
    {#snippet row(playlist)}
      <PlaylistCard {playlist} {onopen} />
    {/snippet}
  </VirtualRows>
</div>
