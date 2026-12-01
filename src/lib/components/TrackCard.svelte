<script lang="ts">
  import type { TrackRow } from '../ipc';
  import { UNPLAYABLE } from '../format';
  import CoverArt from './CoverArt.svelte';

  interface Props {
    track: TrackRow;
    onplay: () => void;
  }

  let { track, onplay }: Props = $props();
  const artists = $derived(track.artists.join(', '));
</script>

{#snippet face()}
  <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} size={300} />
  <span class="card-title">{track.title}</span>
  <span class="card-meta">
    <span class="min-w-0 truncate">
      {#if track.unplayable}<span class="font-semibold">{UNPLAYABLE[track.unplayable]}</span> ·
      {/if}{artists}
    </span>
  </span>
{/snippet}

{#if track.unplayable}
  <!-- Switched off, like a table row: nothing to press. -->
  <div class="card card-off w-full text-left" title={track.title} data-unplayable={track.unplayable}>
    {@render face()}
  </div>
{:else}
  <button
    type="button"
    class="card w-full text-left"
    title={track.title}
    aria-label="Play {track.title}, {artists}"
    onclick={onplay}
  >
    {@render face()}
  </button>
{/if}
