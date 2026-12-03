<script lang="ts">
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { releasePointerFocus } from '../focus';
  import type { PlayerStore } from '../stores/player.svelte';

  interface Props {
    player: PlayerStore;
    onclose: () => void;
    view: 'next' | 'history';
    upcoming: number;
    playedCount: number;
    onToggleView: () => void;
  }

  let { player, onclose, view, upcoming, playedCount, onToggleView }: Props = $props();
</script>

<div class="flex items-center justify-between gap-3">
  <h2 class="shelf-title">Queue</h2>
  <button
    type="button"
    class="step"
    aria-label="Close queue"
    onclick={(event) => {
      releasePointerFocus(event);
      onclose();
    }}
  >
    <XIcon size={16} aria-hidden="true" />
  </button>
</div>

<div class="flex items-center justify-between gap-3">
  <h3 class="queue-label">{view === 'history' ? 'History' : 'Next up'}</h3>
  {#if view === 'next' && upcoming > 0}
    <button
      type="button"
      class="chip"
      onclick={(event) => {
        releasePointerFocus(event);
        void player.clearQueue();
      }}
    >
      Clear queue
    </button>
  {/if}
  {#if playedCount > 0}
    <button
      type="button"
      class="chip"
      onclick={(event) => {
        releasePointerFocus(event);
        onToggleView();
      }}
    >
      {view === 'history' ? 'Show next up' : 'Show history'}
    </button>
  {/if}
</div>
