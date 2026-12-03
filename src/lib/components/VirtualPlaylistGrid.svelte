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
      // card-grid extends 10px on either side to align its cards with the section.
      const width = element.clientWidth + 20;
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

  const rows = $derived.by(() =>
    Array.from({ length: Math.ceil(playlists.length / columns) }, (_, row) =>
      playlists.slice(row * columns, (row + 1) * columns),
    ),
  );
</script>

<div class="playlist-grid-viewport" bind:this={viewport}>
  <VirtualRows
    items={rows}
    {rowHeight}
    {labelledby}
    key={(row) => row[0].id}
    class="playlist-grid-rows"
    rowClass="playlist-grid-row"
  >
    {#snippet row(playlistsInRow)}
      <ul class="card-grid">
        {#each playlistsInRow as playlist (playlist.id)}
          <li class="min-w-0">
            <PlaylistCard {playlist} {onopen} />
          </li>
        {/each}
      </ul>
    {/snippet}
  </VirtualRows>
</div>
