<!--
  One section of playlist cards: the measurement and the windowed rows live in
  ItemGrid, the cards here.
-->
<script lang="ts">
  import type { PlaylistSummary } from '../ipc';
  import PlaylistCard from './PlaylistCard.svelte';
  import ItemGrid from './ItemGrid.svelte';

  interface Props {
    playlists: PlaylistSummary[];
    labelledby: string;
    onopen: (id: string) => void;
  }

  let { playlists, labelledby, onopen }: Props = $props();
</script>

<ItemGrid
  items={playlists}
  {labelledby}
  key={(playlist) => playlist.id}
  rowClass="playlist-grid-item"
>
  {#snippet row(playlist: PlaylistSummary)}
    <PlaylistCard {playlist} {onopen} />
  {/snippet}
</ItemGrid>
