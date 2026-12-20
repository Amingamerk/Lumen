<!--
  Docked Now Playing view above PlayerBar: large cover on the left, tabs on the
  right: Up next (the Queue), Related (radio tracks), and Lyrics (synced LRCLIB).
-->
<script lang="ts">
  import BroadcastIcon from 'phosphor-svelte/lib/BroadcastIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { dialogFocus, releasePointerFocus } from '../focus';
  import { formatDuration } from '../format';
  import { useRadio } from '../radio';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlayerStore } from '../stores/player.svelte';
  import type { QueueStore } from '../stores/queue.svelte';
  import CoverArt from './CoverArt.svelte';
  import LikeButton from './LikeButton.svelte';
  import LyricsPanel from './LyricsPanel.svelte';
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

  type Tab = 'queue' | 'related' | 'lyrics';
  const TABS: { id: Tab; label: string }[] = [
    { id: 'queue', label: 'Up next' },
    { id: 'related', label: 'Related' },
    { id: 'lyrics', label: 'Lyrics' },
  ];

  let activeTab = $state<Tab>('queue');
  let tabListEl = $state<HTMLElement>();

  const current = $derived(player.state?.current ?? null);
  const canStartRadio = $derived(
    current !== null && current.track.sources.length > 0 && !current.track.unplayable,
  );
  const radio = useRadio();
  const queueRevision = $derived(player.state?.queueRevision);
  const queueItems = $derived(queue.upNext?.items ?? []);
  const relatedTracks = $derived(queueItems.filter((item) => item.autoplay));
  const shownItems = $derived(activeTab === 'queue' ? queueItems : relatedTracks);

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
  aria-label="Now playing view"
  use:dialogFocus={{ onclose, initial: '[data-close]', trap: false }}
>
  <div class="now-playing-header" data-titlebar>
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
      {#if activeTab === 'lyrics'}
        <LyricsPanel {player} trackId={current?.track.id ?? null} />
      {:else if shownItems.length === 0}
        <div class="now-playing-empty-pane">
          {#if activeTab === 'related'}
            <p class="font-semibold text-ink">No related tracks</p>
            <p class="text-ink-faint text-meta">
              {canStartRadio
                ? 'Related shows radio and autoplay picks for what is playing.'
                : 'Play a song from YouTube Music, SoundCloud, or Spotify to get related tracks.'}
            </p>
            {#if canStartRadio && current && radio}
              <button
                type="button"
                class="btn btn-primary btn-sm mt-2"
                onclick={(event) => {
                  releasePointerFocus(event);
                  radio(current.track.id);
                }}
              >
                <BroadcastIcon size={15} aria-hidden="true" />
                <span>Start radio from {current.track.title}</span>
              </button>
            {/if}
          {:else}
            <p class="text-ink-faint">Nothing up next</p>
          {/if}
        </div>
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
                {#if activeTab === 'queue' && item.autoplay}
                  <span class="now-playing-row-tag">Radio</span>
                {/if}
                {#if item.track.durationMs > 0}
                  <span class="now-playing-row-time">
                    {formatDuration(item.track.durationMs)}
                  </span>
                {/if}
              </button>
              {#if radio && !item.track.unplayable}
                <RadioButton title={item.track.title} onstart={() => radio(item.track.id)} />
              {:else if radio}
                <span class="w-8 flex-none" aria-hidden="true"></span>
              {/if}
            </li>
          {/each}
        </ol>
      {/if}
    </div>
  </div>
</div>

<style>
  /* Now Playing docked view (sits above PlayerBar, below dialogs & toasts) */
  .now-playing-view {
    position: fixed;
    top: 0;
    right: 0;
    bottom: var(--player-height);
    left: 0;
    z-index: var(--z-drawer);
    display: flex;
    flex-direction: column;
    gap: 20px;
    padding: calc(var(--caption-height) + 8px) var(--page-pad) 24px;
    background: var(--color-night);
    color: var(--color-ink);
  }

  .now-playing-header {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .now-playing-tabs {
    display: flex;
    gap: 16px;
  }

  .now-playing-tab {
    padding: 6px 4px;
    border-bottom: 2px solid transparent;
    color: var(--color-ink-faint);
    font-family: var(--font-display);
    font-size: 1.05rem;
    font-weight: 700;
    cursor: pointer;
  }

  .now-playing-tab:hover {
    color: var(--color-ink);
  }

  .now-playing-tab[aria-selected='true'] {
    border-bottom-color: var(--color-lume);
    color: var(--color-lume-hi);
  }

  .now-playing-body {
    display: grid;
    grid-template-columns: minmax(200px, clamp(220px, 32vw, 320px)) minmax(0, 1fr);
    align-items: center;
    gap: clamp(20px, 4vw, 48px);
    flex: 1;
    min-height: 0;
    width: 100%;
    max-width: 72rem;
    margin-inline: auto;
  }

  @media (max-width: 760px) {
    .now-playing-body {
      grid-template-columns: minmax(0, 1fr);
      align-items: stretch;
    }
  }

  .now-playing-feature {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-width: 0;
  }

  .now-playing-cover {
    width: min(100%, clamp(180px, 28vw, 300px));
    aspect-ratio: 1;
    margin-bottom: 18px;
    overflow: hidden;
    border-radius: var(--radius-card);
    box-shadow: 0 24px 48px -20px rgb(4 3 9 / 0.9);
  }

  .now-playing-empty {
    display: grid;
    place-items: center;
    background: var(--color-deck);
    color: var(--color-ink-faint);
  }

  .now-playing-title {
    width: 100%;
    margin-bottom: 4px;
    overflow: hidden;
    font-family: var(--font-display);
    font-size: 1.5rem;
    font-weight: 700;
    text-align: center;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .now-playing-artists {
    width: 100%;
    margin-bottom: 14px;
    overflow: hidden;
    color: var(--color-ink-faint);
    font-size: var(--text-body);
    text-align: center;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .now-playing-pane {
    display: flex;
    flex-direction: column;
    height: 100%;
    max-height: 100%;
    min-height: 200px;
    padding: 16px;
    border: 1px solid var(--color-edge);
    border-radius: var(--radius-card);
    background: var(--color-deck);
  }

  .now-playing-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .now-playing-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 8px 4px 4px;
    border-radius: var(--radius-row);
  }

  .now-playing-row:hover {
    background: var(--color-raise);
  }

  .now-playing-row-btn {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 12px;
    min-width: 0;
    padding: 4px;
    border-radius: var(--radius-row);
    text-align: left;
    cursor: pointer;
  }

  .now-playing-row-btn:disabled {
    cursor: default;
    opacity: 0.5;
  }

  .now-playing-row-art {
    flex: none;
    width: 40px;
    height: 40px;
  }

  .now-playing-row-art :global(.art) {
    align-items: center;
    justify-content: center;
    padding: 0;
  }

  .now-playing-empty-pane {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 24px;
    text-align: center;
  }

  .now-playing-row-tag {
    flex: none;
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--color-raise);
    color: var(--color-ink-faint);
    font-size: 11px;
    font-weight: 600;
  }

  .now-playing-row-time {
    flex: none;
    color: var(--color-ink-faint);
    font-size: var(--text-table);
    font-variant-numeric: tabular-nums;
  }

  @media (prefers-reduced-motion: no-preference) {
    .now-playing-tab,
    .now-playing-row {
      transition:
        background-color var(--duration-hover) var(--ease-glide),
        color var(--duration-hover) var(--ease-glide);
    }
  }
</style>
