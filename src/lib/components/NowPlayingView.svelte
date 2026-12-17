<!--
  Docked Now Playing view above PlayerBar: large cover on the left, tabs on the
  right: Up next (the Queue) and Related (radio tracks), no lyrics.
-->
<script lang="ts">
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { dialogFocus, releasePointerFocus } from '../focus';
  import { formatDuration } from '../format';
  import { useRadio } from '../radio';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlayerStore } from '../stores/player.svelte';
  import type { QueueStore } from '../stores/queue.svelte';
  import CoverArt from './CoverArt.svelte';
  import LikeButton from './LikeButton.svelte';
  import RadioButton from './RadioButton.svelte';

  interface Props {
    player: PlayerStore;
    queue: QueueStore;
    library: LibraryStore;
    onclose: () => void;
  }

  let { player, queue, library, onclose }: Props = $props();

  /** How many upcoming rows the view lists. */
  const UP_NEXT_ROWS = 50;

  type Tab = 'queue' | 'related';
  const TABS: { id: Tab; label: string }[] = [
    { id: 'queue', label: 'Up next' },
    { id: 'related', label: 'Related' },
  ];

  let activeTab = $state<Tab>('queue');
  let tabListEl = $state<HTMLElement>();

  const current = $derived(player.state?.current ?? null);
  const radio = useRadio();
  const queueRevision = $derived(player.state?.queueRevision);
  const queueItems = $derived(queue.upNext?.items ?? []);
  const relatedTracks = $derived(queueItems.filter((item) => item.autoplay));
  const shownItems = $derived(activeTab === 'queue' ? queueItems : relatedTracks);
  const emptyText = $derived(activeTab === 'queue' ? 'Nothing up next' : 'No related tracks');

  // The view loads its own window: the panel may be closed, and its window is its own.
  $effect(() => {
    if (queueRevision === undefined) return;
    void queue.loadUpNext(UP_NEXT_ROWS);
  });

  $effect(() => {
    const id = current?.track.id;
    if (id) void library.watch([id]);
  });

  function onTabKeyDown(event: KeyboardEvent, index: number) {
    let next: number | null = null;
    if (event.key === 'ArrowRight') next = (index + 1) % TABS.length;
    else if (event.key === 'ArrowLeft') next = (index - 1 + TABS.length) % TABS.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = TABS.length - 1;
    if (next === null) return;
    event.preventDefault();
    const target = TABS[next];
    activeTab = target.id;
    tabListEl?.querySelector<HTMLButtonElement>(`#now-playing-tab-${target.id}`)?.focus();
  }
</script>

<div
  class="now-playing-view scroller"
  role="dialog"
  aria-modal="true"
  aria-label="Now playing view"
  use:dialogFocus={{ onclose, initial: '[data-close]' }}
>
  <div class="now-playing-header">
    <div bind:this={tabListEl} class="now-playing-tabs" role="tablist" aria-label="Now playing tabs">
      {#each TABS as tab, index (tab.id)}
        <button
          id="now-playing-tab-{tab.id}"
          type="button"
          role="tab"
          class="now-playing-tab"
          aria-selected={activeTab === tab.id}
          aria-controls="now-playing-panel-{tab.id}"
          tabindex={activeTab === tab.id ? 0 : -1}
          onclick={(event) => {
            releasePointerFocus(event);
            activeTab = tab.id;
          }}
          onkeydown={(event) => onTabKeyDown(event, index)}
        >
          {tab.label}
        </button>
      {/each}
    </div>
    <button
      type="button"
      class="step"
      data-close
      aria-label="Close now playing view"
      onclick={(event) => {
        releasePointerFocus(event);
        onclose();
      }}
    >
      <XIcon size={20} aria-hidden="true" />
    </button>
  </div>

  <div class="now-playing-body">
    <div class="now-playing-feature">
      {#if current}
        {@const track = current.track}
        {@const artists = track.artists.join(', ')}
        <div class="now-playing-cover">
          <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} size={300} />
        </div>
        <h2 class="now-playing-title" title={track.title}>{track.title}</h2>
        <p class="now-playing-artists" title={artists}>{artists}</p>
        <div class="flex items-center gap-3">
          {#if track.sources.length > 0}
            <LikeButton
              liked={library.isLiked(track.id)}
              title={track.title}
              ontoggle={() => void library.toggle(track.id)}
            />
          {/if}
          {#if track.sources.length > 0 && !track.unplayable && radio}
            <RadioButton title={track.title} onstart={() => radio(track.id)} />
          {/if}
        </div>
      {:else}
        <div class="now-playing-cover now-playing-empty">Nothing playing</div>
      {/if}
    </div>

    <div
      id="now-playing-panel-{activeTab}"
      class="now-playing-pane scroller"
      role="tabpanel"
      aria-labelledby="now-playing-tab-{activeTab}"
      tabindex="0"
    >
      {#if shownItems.length === 0}
        <p class="text-ink-faint">{emptyText}</p>
      {:else}
        <ol class="now-playing-list">
          {#each shownItems as item (item.key)}
            {@const artists = item.track.artists.join(', ')}
            <li class="now-playing-row">
              <button
                type="button"
                class="now-playing-row-btn"
                aria-label="Play {item.track.title}"
                disabled={!!item.track.unplayable}
                onclick={(event) => {
                  releasePointerFocus(event);
                  void player.jumpToQueueEntry(item.key);
                }}
              >
                <span class="now-playing-row-art">
                  <CoverArt
                    title={item.track.title}
                    trackId={item.track.hasArt ? item.track.id : null}
                  />
                </span>
                <span class="min-w-0 flex-1 text-left">
                  <span class="block truncate font-semibold" title={item.track.title}>
                    {item.track.title}
                  </span>
                  <span class="text-ink-faint text-table block truncate" title={artists}>
                    {artists}
                  </span>
                </span>
                {#if item.track.durationMs > 0}
                  <span class="now-playing-row-time">
                    {formatDuration(item.track.durationMs)}
                  </span>
                {/if}
              </button>
              {#if radio && !item.track.unplayable}
                <RadioButton title={item.track.title} onstart={() => radio(item.track.id)} />
              {/if}
            </li>
          {/each}
        </ol>
      {/if}
    </div>
  </div>
</div>
