<script lang="ts">
  import XIcon from '../icons/XIcon.svelte';
  import { releasePointerFocus } from '../focus';
  import type { PlayerStore } from '../stores/player.svelte';

  interface Props {
    player: PlayerStore;
    onclose: () => void;
    view: 'next' | 'history';
    upcoming: number;
    playedCount: number;
    onToggleView: () => void;
    /** Asks for a name to save the Queue under. */
    onsave?: () => void;
  }

  let { player, onclose, view, upcoming, playedCount, onToggleView, onsave }: Props = $props();

  const current = $derived(player.state?.current ?? null);
</script>

<div class="flex items-center justify-between gap-3" data-titlebar>
  <h2 class="shelf-title mr-auto">Queue</h2>
  <!-- In the title row: the row under it already holds two buttons. -->
  {#if onsave && view === 'next' && (current || upcoming > 0)}
    <button
      type="button"
      class="btn btn-secondary btn-sm"
      onclick={(event) => {
        releasePointerFocus(event);
        onsave();
      }}
    >
      Save as playlist
    </button>
  {/if}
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

{#if current}
  {@const artists = current.track.artists.join(', ')}
  <section>
    <h3 class="queue-label">Now playing</h3>
    <p class="truncate text-[15px] font-semibold" title={current.track.title}>
      {current.track.title}
    </p>
    <p class="text-ink-faint truncate text-[13px]" title={artists}>{artists}</p>
  </section>
{/if}

<div class="flex items-center justify-between gap-3">
  <h3 class="queue-label">{view === 'history' ? 'History' : 'Next up'}</h3>
  {#if view === 'next' && upcoming > 0}
    <button
      type="button"
      class="btn btn-secondary btn-sm"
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
      class="btn btn-secondary btn-sm"
      onclick={(event) => {
        releasePointerFocus(event);
        onToggleView();
      }}
    >
      {view === 'history' ? 'Show next up' : 'Show history'}
    </button>
  {/if}
</div>
