<script lang="ts">
  import { countLabel } from '../format';
  import type { PlaylistSummary } from '../ipc';
  import CoverArt from './CoverArt.svelte';
  import Card from './ui/Card.svelte';
  import { SOURCE_BADGES, SOURCE_NAMES } from '../sources';
  import SourceBadge from './SourceBadge.svelte';

  interface Props {
    playlist: PlaylistSummary;
    onopen: (id: string) => void;
  }

  let { playlist, onopen }: Props = $props();

</script>

<Card
  title={playlist.name}
  label="{playlist.name}, playlist{playlist.importedFrom
    ? ` from ${SOURCE_NAMES[playlist.importedFrom]}`
    : ''}, {countLabel(playlist.trackCount, 'track', 'tracks')}"
  href="#playlist/{playlist.id}"
  onopen={() => onopen(playlist.id)}
>
  {#snippet cover()}
    <CoverArt title={playlist.name} trackId={playlist.coverTrack} size={300} />
  {/snippet}
  {#snippet subtitle()}
    <span class="min-w-0 truncate">{countLabel(playlist.trackCount, 'track', 'tracks')}</span>
    {#if playlist.importedFrom}
      <SourceBadge source={playlist.importedFrom} badge={SOURCE_BADGES[playlist.importedFrom]} />
    {/if}
  {/snippet}
</Card>
