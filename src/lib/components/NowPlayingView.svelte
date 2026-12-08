<!--
  Full-window Now Playing view: large cover on the left, tabs on the right:
  Up next (the Queue) and Related (radio tracks from useRadio()), no lyrics.
-->
<script lang="ts">
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { releasePointerFocus } from '../focus';
  import { useRadio } from '../radio';
  import type { PlayerStore } from '../stores/player.svelte';
  import type { QueueStore } from '../stores/queue.svelte';
  import CoverArt from './CoverArt.svelte';
  import RadioButton from './RadioButton.svelte';
  import LikeButton from './LikeButton.svelte';

  interface Props {
    player: PlayerStore;
    queue: QueueStore;
    onclose: () => void;
  }

  let { player, queue, onclose }: Props = $props();

  let activeTab = $state<'queue' | 'related'>('queue');

  const current = $derived(player.state?.current ?? null);
  const radio = useRadio();
  const queueItems = $derived(queue.slice?.items ?? []);
  const relatedTracks = $derived(queueItems.filter((item) => item.autoplay));
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      onclose();
    }
  }}
/>

<div
  class="fixed inset-0 z-50 flex flex-col p-8 bg-night text-ink overflow-y-auto"
  role="dialog"
  aria-label="Now playing view"
>
  <div class="flex items-center justify-between mb-8">
    <div class="flex gap-6" role="tablist" aria-label="Now playing tabs">
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'queue'}
        class="text-lg font-bold px-3 py-1 rounded transition-colors {activeTab === 'queue'
          ? 'text-lume border-b-2 border-lume'
          : 'text-ink-faint hover:text-ink'}"
        onclick={() => (activeTab = 'queue')}
      >
        Up next
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'related'}
        class="text-lg font-bold px-3 py-1 rounded transition-colors {activeTab === 'related'
          ? 'text-lume border-b-2 border-lume'
          : 'text-ink-faint hover:text-ink'}"
        onclick={() => (activeTab = 'related')}
      >
        Related
      </button>
    </div>
    <button
      type="button"
      class="step"
      aria-label="Close now playing view"
      onclick={(event) => {
        releasePointerFocus(event);
        onclose();
      }}
    >
      <XIcon size={20} aria-hidden="true" />
    </button>
  </div>

  <div class="flex flex-1 gap-16 items-center max-w-6xl mx-auto w-full">
    <!-- Left: 300px cover and track details -->
    <div class="flex flex-col items-center flex-none w-[300px]">
      {#if current}
        {@const track = current.track}
        {@const artists = track.artists.join(', ')}
        <div class="w-[300px] h-[300px] mb-6 rounded-md overflow-hidden shadow-2xl">
          <CoverArt title={track.album ?? track.title} trackId={track.hasArt ? track.id : null} size={300} />
        </div>
        <h2 class="text-2xl font-bold truncate w-full text-center mb-2" title={track.title}>{track.title}</h2>
        <p class="text-ink-faint truncate w-full text-center text-sm mb-4" title={artists}>{artists}</p>
        <div class="flex items-center gap-3">
          {#if track.sources.length > 0}
            <LikeButton liked={false} title={track.title} ontoggle={() => {}} />
          {/if}
          {#if track.sources.length > 0 && !track.unplayable && radio}
            <RadioButton title={track.title} onstart={() => radio(track.id)} />
          {/if}
        </div>
      {:else}
        <div class="w-[300px] h-[300px] bg-deck rounded-md flex items-center justify-center text-ink-faint mb-6">
          Nothing playing
        </div>
      {/if}
    </div>

    <!-- Right: Tab pane -->
    <div class="flex-1 flex flex-col h-[500px] bg-deck rounded-lg p-6 overflow-y-auto">
      {#if activeTab === 'queue'}
        <h3 class="text-lg font-bold mb-4">Up next</h3>
        {#if queueItems.length === 0}
          <p class="text-ink-faint">Nothing up next</p>
        {:else}
          <ol class="flex flex-col gap-2">
            {#each queueItems as item (item.key)}
              {@const artists = item.track.artists.join(', ')}
              <li class="flex items-center justify-between p-2 rounded hover:bg-raise transition-colors">
                <div class="min-w-0 flex-1">
                  <p class="truncate font-semibold">{item.track.title}</p>
                  <p class="text-ink-faint text-xs truncate">{artists}</p>
                </div>
                {#if radio && !item.track.unplayable}
                  <RadioButton title={item.track.title} onstart={() => radio(item.track.id)} />
                {/if}
              </li>
            {/each}
          </ol>
        {/if}
      {:else}
        <h3 class="text-lg font-bold mb-4">Related</h3>
        {#if relatedTracks.length === 0}
          <p class="text-ink-faint">No related tracks</p>
        {:else}
          <ol class="flex flex-col gap-2">
            {#each relatedTracks as item (item.key)}
              {@const artists = item.track.artists.join(', ')}
              <li class="flex items-center justify-between p-2 rounded hover:bg-raise transition-colors">
                <div class="min-w-0 flex-1">
                  <p class="truncate font-semibold">{item.track.title}</p>
                  <p class="text-ink-faint text-xs truncate">{artists}</p>
                </div>
                {#if radio && !item.track.unplayable}
                  <RadioButton title={item.track.title} onstart={() => radio(item.track.id)} />
                {/if}
              </li>
            {/each}
          </ol>
        {/if}
      {/if}
    </div>
  </div>
</div>
