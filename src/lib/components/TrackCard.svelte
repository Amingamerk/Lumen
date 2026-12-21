<script lang="ts">
  import type { TrackRow } from '../ipc';
  import { UNPLAYABLE } from '../format';
  import CoverArt from './CoverArt.svelte';
  import Card from './ui/Card.svelte';
  import type { MenuItem } from './ui/menu.svelte';
  import UnmatchedLabel from './UnmatchedLabel.svelte';
  import { usePlayback } from '../playback';

  interface Props {
    track: TrackRow;
    onplay: () => void;
    onmenu?: MenuItem[] | (() => MenuItem[]);
  }

  let { track, onplay, onmenu }: Props = $props();
  const artists = $derived(track.artists.join(', '));
  const connected = usePlayback();
  // A song with no match plays only on the Spotify playback account.
  const waiting = $derived(track.unmatched === true && !connected());
</script>

<Card
  title={track.title}
  label="Play {track.title}, {artists}"
  {onplay}
  {onmenu}
  off={waiting || !!track.unplayable}
  data-unmatched={waiting || undefined}
  data-unplayable={track.unplayable}
>
  {#snippet cover()}
    <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} size={300} />
  {/snippet}
  {#snippet subtitle()}
    <span class="min-w-0 truncate">
      {#if waiting}<UnmatchedLabel /> ·
      {:else if track.unplayable}<span class="font-semibold">{UNPLAYABLE[track.unplayable]}</span> ·
      {/if}{artists}
    </span>
  {/snippet}
</Card>
