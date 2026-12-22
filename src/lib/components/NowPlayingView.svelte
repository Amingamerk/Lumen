<!--
  Now Playing, shown in the main stage so the sidebar, top bar and player bar stay:
  the large cover centred, and a docked panel on the right with the tabs Up next
  (the Queue), Related (songs like the playing one, asked for only while that tab
  is open, apart from the Queue), and Lyrics (synced LRCLIB, asked for once per
  song here; the tab is disabled when there are none).
-->
<script lang="ts">
  import BroadcastIcon from '../icons/BroadcastIcon.svelte';
  import CornersInIcon from '../icons/CornersInIcon.svelte';
  import CornersOutIcon from '../icons/CornersOutIcon.svelte';
  import ListPlusIcon from '../icons/ListPlusIcon.svelte';
  import PauseIcon from '../icons/PauseIcon.svelte';
  import PlayIcon from '../icons/PlayIcon.svelte';
  import SidebarSimpleIcon from '../icons/SidebarSimpleIcon.svelte';
  import SkipForwardIcon from '../icons/SkipForwardIcon.svelte';
  import XIcon from '../icons/XIcon.svelte';
  import { describeError } from '../errors';
  import type { LyricsState } from './LyricsPanel.svelte';
  import { untrack } from 'svelte';
  import { dialogFocus, releasePointerFocus } from '../focus';
  import { formatDuration, UNPLAYABLE } from '../format';
  import type { QueuePlacement, TrackRow, TrackLyrics } from '../ipc';
  import { usePlayback } from '../playback';
  import { useRadio } from '../radio';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlayerStore } from '../stores/player.svelte';
  import type { QueueStore } from '../stores/queue.svelte';
  import CoverArt from './CoverArt.svelte';
  import LikeButton from './LikeButton.svelte';
  import NowPlayingBackdrop from './NowPlayingBackdrop.svelte';
  import NowPlayingCinemaControls from './NowPlayingCinemaControls.svelte';
  import LyricsPanel from './LyricsPanel.svelte';
  import RadioButton from './RadioButton.svelte';
  import ChromeIcon from './ui/ChromeIcon.svelte';
  import ContextMenu from './ui/ContextMenu.svelte';
  import IconButton from './ui/IconButton.svelte';
  import Tooltip from './ui/Tooltip.svelte';
  import { MenuState } from './ui/menu.svelte';
  import { buildTrackMenuItems } from '../trackMenu';

  interface Props {
    player: PlayerStore;
    queue: QueueStore;
    library: LibraryStore;
    onclose: () => void;
    /** Whether the sidebar is on show. Without a toggle there is no button for it. */
    sidebarShown?: boolean;
    ontogglesidebar?: () => void;
    /** Adds a song to the Queue, and says so. Without it, rows have no queue buttons. */
    onqueue?: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens the choice of a playlist for a song. */
    onadd?: (track: TrackRow) => void;
    /** Whether the window is fullscreen: the view then is the whole screen. */
    fullscreen?: boolean;
    /** Enters or leaves fullscreen. Without it there is no button and F11 is left alone. */
    ontogglefullscreen?: () => void;
    /** Whether the window is the mini player: the backdrop then stands still. */
    mini?: boolean;
  }

  let {
    player,
    queue,
    library,
    onclose,
    sidebarShown = true,
    ontogglesidebar,
    onqueue,
    onadd,
    fullscreen = false,
    ontogglefullscreen,
    mini = false,
  }: Props = $props();

  /** How many upcoming rows the view lists. */
  const UP_NEXT_ROWS = 50;

  type Tab = 'queue' | 'related' | 'lyrics';
  const TABS: { id: Tab; label: string }[] = [
    { id: 'queue', label: 'Up next' },
    { id: 'related', label: 'Related' },
    { id: 'lyrics', label: 'Lyrics' },
  ];

  let activeTab = $state<Tab>('queue');
  let dockOpen = $state(true);
  let tabListEl = $state<HTMLElement>();

  const current = $derived(player.state?.current ?? null);
  const isPlaying = $derived(player.state?.status === 'playing');
  // A song on its way counts as playing, so the backdrop does not stop between two songs.
  const resting = $derived(
    !isPlaying &&
      player.state?.status !== 'loading' &&
      player.state?.status !== 'reconnecting',
  );

  /** What the Lyrics tab and its panel share: one fetch per song, cached in Rust. */
  let lyrics = $state.raw<LyricsState>({ loading: false, error: null, lyrics: null });
  let lyricsSeq = 0;
  let lyricsFor: string | null = null;

  function loadLyrics(id: string) {
    const seq = ++lyricsSeq;
    lyricsFor = id;
    lyrics = { loading: true, error: null, lyrics: null };
    player.getLyrics(id).then(
      (result: TrackLyrics) => {
        if (seq === lyricsSeq) lyrics = { loading: false, error: null, lyrics: result };
      },
      (error: unknown) => {
        if (seq === lyricsSeq) lyrics = { loading: false, error: describeError(error), lyrics: null };
      },
    );
  }

  const currentId = $derived(current && !current.track.unplayable ? current.track.id : null);
  $effect(() => {
    const id = currentId;
    if (id === lyricsFor) return;
    if (!id) {
      lyricsSeq += 1;
      lyricsFor = null;
      lyrics = { loading: false, error: null, lyrics: null };
      return;
    }
    untrack(() => loadLyrics(id));
  });

  /** Lyrics can be shown unless a song is not playing or none were found. */
  const lyricsAvailable = $derived(
    currentId !== null &&
      !lyrics.error &&
      (lyrics.loading || (lyrics.lyrics !== null && lyrics.lyrics.status !== 'notFound')),
  );
  const tabOff = (id: Tab) => id === 'lyrics' && !lyricsAvailable;

  // On the Lyrics tab when the song changes to one without lyrics: back to Up next.
  $effect(() => {
    if (activeTab === 'lyrics' && !lyricsAvailable) activeTab = 'queue';
  });
  const canStartRadio = $derived(
    current !== null && current.track.sources.length > 0 && !current.track.unplayable,
  );
  const radio = useRadio();
  const queueRevision = $derived(player.state?.queueRevision);
  const queueItems = $derived(queue.upNext?.items ?? []);
  const moreInQueue = $derived(
    Math.max(0, (queue.upNext?.total ?? 0) - (queue.upNext?.offset ?? 0) - queueItems.length),
  );
  const connected = usePlayback();
  const relatedMenu = new MenuState();

  /** What the Related tab holds: songs like the playing one, apart from the Queue. */
  type Related =
    | { status: 'idle' }
    | { status: 'loading' }
    | { status: 'failed'; message: string }
    | { status: 'ready'; songs: TrackRow[] };
  let related = $state.raw<Related>({ status: 'idle' });
  const relatedSongs = $derived(related.status === 'ready' ? related.songs : []);
  /** Counts presses of "Try again", so the same song is asked about once more. */
  let attempt = $state(0);

  // A string, so a player event for the same song does not ask again.
  const relatedId = $derived(current?.track.id ?? null);

  // Asked for only while the tab is open, and again if the song changes. An
  // answer for a song that has gone, or a tab that closed, is dropped.
  $effect(() => {
    const id = relatedId;
    void attempt;
    relatedMenu.close();
    if (activeTab !== 'related' || !id) {
      related = { status: 'idle' };
      return;
    }
    let stale = false;
    related = { status: 'loading' };
    player.getRelatedTracks(id).then(
      (songs) => {
        if (!stale) {
          related = { status: 'ready', songs };
          if (songs.length > 0) void library.watch(songs.map((song) => song.id));
        }
      },
      (error: unknown) => {
        if (!stale) related = { status: 'failed', message: describeError(error) };
      },
    );
    return () => {
      stale = true;
    };
  });

  /** Escape steps back one level: a menu, then fullscreen, then the view. */
  function closeView() {
    if (relatedMenu.open) {
      relatedMenu.close();
      return;
    }
    if (fullscreen && ontogglefullscreen) {
      ontogglefullscreen();
      return;
    }
    onclose();
  }

  // Rust drives fullscreen, so the webview's own F11 is held back.
  function onWindowKeyDown(event: KeyboardEvent) {
    if (event.key !== 'F11' || !ontogglefullscreen || event.defaultPrevented) return;
    event.preventDefault();
    ontogglefullscreen();
  }

  /** Plays the list of related songs from this one. */
  function playRelated(songs: TrackRow[], at: number) {
    void library.play({ kind: 'row', ids: songs.map((song) => song.id) }, at, songs[at].id);
  }

  // The view loads its own window: the panel may be closed, and its window is its own.
  $effect(() => {
    if (queueRevision === undefined || activeTab !== 'queue') return;
    void queue.loadUpNext(UP_NEXT_ROWS);
  });

  $effect(() => {
    const id = current?.track.id;
    if (id) void library.watch([id]);
  });

  function onTabKeyDown(event: KeyboardEvent, index: number) {
    const on = TABS.filter((tab) => !tabOff(tab.id));
    const at = on.findIndex((tab) => tab.id === TABS[index].id);
    let next: number | null = null;
    if (event.key === 'ArrowRight') next = (at + 1) % on.length;
    else if (event.key === 'ArrowLeft') next = (at - 1 + on.length) % on.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = on.length - 1;
    if (next === null) return;
    event.preventDefault();
    const target = on[next];
    activeTab = target.id;
    tabListEl?.querySelector<HTMLButtonElement>(`#now-playing-tab-${target.id}`)?.focus();
  }
</script>

<svelte:window onkeydown={onWindowKeyDown} />

<div
  class="now-playing-view"
  data-fullscreen={fullscreen ? '' : undefined}
  data-dock-hidden={!dockOpen ? '' : undefined}
  role="dialog"
  aria-label="Now playing view"
  use:dialogFocus={{ onclose: closeView, initial: '[data-close]', trap: false }}
>
  <NowPlayingBackdrop
    artId={current?.track.hasArt ? current.track.id : null}
    {fullscreen}
    {mini}
    {resting}
  />

  {#if ontogglesidebar && !fullscreen}
    <div class="now-playing-sidebar-toggle">
      <Tooltip label={sidebarShown ? 'Tuck the sidebar away' : 'Pull out the sidebar'}>
        <IconButton
          label={sidebarShown ? 'Tuck the sidebar away' : 'Pull out the sidebar'}
          variant="raised"
          aria-expanded={sidebarShown}
          onclick={ontogglesidebar}
        >
          <ChromeIcon name="panel" />
        </IconButton>
      </Tooltip>
    </div>
  {/if}

  <div class="now-playing-feature">
    {#if current}
      {@const track = current.track}
      {@const artists = track.artists.join(', ')}
      <button
        type="button"
        class="now-playing-cover now-playing-cover-btn"
        aria-label="{isPlaying ? 'Pause' : 'Play'} {track.title}"
        onclick={(event) => {
          releasePointerFocus(event);
          void player.togglePlay();
        }}
      >
        <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} size={800} />
        <span class="now-playing-cover-icon" aria-hidden="true">
          {#if isPlaying}
            <PauseIcon size={40} weight="fill" />
          {:else}
            <PlayIcon size={40} weight="fill" />
          {/if}
        </span>
      </button>
      <h2 class="now-playing-title" title={track.title}>{track.title}</h2>
      <p class="now-playing-artists" title={artists}>{artists}</p>
    {:else}
      <div class="now-playing-cover now-playing-empty">Nothing playing</div>
    {/if}
    {#if fullscreen}
      <NowPlayingCinemaControls {player} {library} />
    {/if}
  </div>

  {#if dockOpen}
  <div class="now-playing-dock">
    <div class="now-playing-header">
      <div bind:this={tabListEl} class="now-playing-tabs" role="tablist" aria-label="Now playing tabs">
        {#each TABS as tab, index (tab.id)}
          {@const off = tabOff(tab.id)}
          <button
            id="now-playing-tab-{tab.id}"
            type="button"
            role="tab"
            class="now-playing-tab"
            aria-selected={activeTab === tab.id}
            aria-controls="now-playing-panel-{tab.id}"
            tabindex={activeTab === tab.id ? 0 : -1}
            disabled={off}
            title={off ? 'No lyrics available' : undefined}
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
      <div class="now-playing-actions">
        <Tooltip label="Hide panel">
          <button
            type="button"
            class="step"
            aria-label="Hide up next panel"
            aria-expanded="true"
            onclick={(event) => {
              releasePointerFocus(event);
              dockOpen = false;
            }}
          >
            <SidebarSimpleIcon size={20} style="transform: scaleX(-1)" aria-hidden="true" />
          </button>
        </Tooltip>
        {#if ontogglefullscreen}
          <Tooltip label={fullscreen ? 'Exit fullscreen (F11)' : 'Fullscreen (F11)'}>
            <button
              type="button"
              class="step"
              aria-label={fullscreen ? 'Exit fullscreen' : 'Enter fullscreen'}
              aria-pressed={fullscreen}
              onclick={(event) => {
                releasePointerFocus(event);
                ontogglefullscreen();
              }}
            >
              {#if fullscreen}
                <CornersInIcon size={20} aria-hidden="true" />
              {:else}
                <CornersOutIcon size={20} aria-hidden="true" />
              {/if}
            </button>
          </Tooltip>
        {/if}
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
    </div>

    <div
      id="now-playing-panel-{activeTab}"
      class="now-playing-pane scroller"
      role="tabpanel"
      aria-labelledby="now-playing-tab-{activeTab}"
      tabindex="0"
    >
      {#if activeTab === 'lyrics'}
        <LyricsPanel
          {player}
          trackId={current?.track.id ?? null}
          preloaded={{ ...lyrics, retry: () => currentId && loadLyrics(currentId) }}
        />
      {:else if activeTab === 'related'}
        {#if !current}
          <div class="now-playing-empty-pane">
            <p class="font-semibold text-ink">No related tracks</p>
            <p class="text-ink-faint text-meta">Play a song to see songs like it.</p>
          </div>
        {:else if related.status === 'failed'}
          <div class="now-playing-empty-pane" role="alert">
            <p class="font-semibold text-ink">Could not load related tracks</p>
            <p class="text-ink-faint text-meta">{related.message}</p>
            <button
              type="button"
              class="btn btn-secondary btn-sm mt-2"
              onclick={(event) => {
                releasePointerFocus(event);
                attempt += 1;
              }}
            >
              Try again
            </button>
          </div>
        {:else if related.status !== 'ready'}
          <div class="now-playing-empty-pane" role="status">
            <p class="text-ink-faint">Finding related tracks…</p>
          </div>
        {:else if relatedSongs.length === 0}
          <div class="now-playing-empty-pane">
            <p class="font-semibold text-ink">No related tracks</p>
            <p class="text-ink-faint text-meta">
              {canStartRadio
                ? 'No similar tracks yet. Start radio to build a mix.'
                : 'Play a song from YouTube Music, SoundCloud, or Spotify to get related tracks.'}
            </p>
            {#if canStartRadio && radio}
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
          </div>
        {:else}
          <ol class="now-playing-list" aria-label="Related tracks">
            {#each relatedSongs as track, at (track.id)}
              {@const artists = track.artists.join(', ')}
              {@const playable = !track.unplayable}
              <li
                class="now-playing-row"
                {...relatedMenu.handler(track.title, () =>
                  buildTrackMenuItems({
                    track,
                    playable,
                    connected: connected(),
                    onqueue: onqueue
                      ? (placement, title) => onqueue(track.id, placement, title)
                      : undefined,
                    onadd: onadd ? () => onadd(track) : undefined,
                    radio: playable ? radio : undefined,
                    isLiked: library.isLiked(track.id),
                    onlike: () => void library.toggle(track.id),
                  }),
                )}
              >
                <button
                  type="button"
                  class="now-playing-row-btn"
                  aria-label="Play {track.title}"
                  disabled={!playable}
                  onclick={(event) => {
                    releasePointerFocus(event);
                    playRelated(relatedSongs, at);
                  }}
                >
                  <span class="now-playing-row-art">
                    <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
                  </span>
                  <span class="min-w-0 flex-1 text-left">
                    <span class="block truncate font-semibold" title={track.title}>
                      {track.title}
                    </span>
                    <span class="text-ink-faint text-table block truncate" title={artists}>
                      {#if track.unplayable}<span class="font-semibold"
                          >{UNPLAYABLE[track.unplayable]}</span
                        > ·
                      {/if}{artists}
                    </span>
                  </span>
                  {#if track.durationMs > 0}
                    <span class="now-playing-row-time">{formatDuration(track.durationMs)}</span>
                  {/if}
                </button>
                {#if onqueue && playable}
                  <button
                    type="button"
                    class="step"
                    aria-label="Play {track.title} next"
                    title="Play next"
                    onclick={(event) => {
                      releasePointerFocus(event);
                      onqueue(track.id, 'next', track.title);
                    }}
                  >
                    <SkipForwardIcon size={17} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    class="step"
                    aria-label="Add {track.title} to the queue"
                    title="Add to queue"
                    onclick={(event) => {
                      releasePointerFocus(event);
                      onqueue(track.id, 'last', track.title);
                    }}
                  >
                    <ListPlusIcon size={17} aria-hidden="true" />
                  </button>
                {/if}
                <LikeButton
                  liked={library.isLiked(track.id)}
                  title={track.title}
                  ontoggle={() => void library.toggle(track.id)}
                />
              </li>
            {/each}
          </ol>
        {/if}
      {:else if queueItems.length === 0}
        <div class="now-playing-empty-pane">
          <p class="text-ink-faint">Nothing up next</p>
        </div>
      {:else}
        <ol class="now-playing-list">
          {#each queueItems as item (item.key)}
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
                {#if item.autoplay}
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
        {#if moreInQueue > 0}
          <p class="now-playing-more text-ink-faint text-meta">+{moreInQueue} more in queue</p>
        {/if}
      {/if}
    </div>
  </div>
  {:else}
    <div class="now-playing-corner-actions">
      <Tooltip label="Show panel">
        <button
          type="button"
          class="step"
          aria-label="Show up next panel"
          aria-expanded="false"
          onclick={(event) => {
            releasePointerFocus(event);
            dockOpen = true;
          }}
        >
          <SidebarSimpleIcon size={20} style="transform: scaleX(-1)" aria-hidden="true" />
        </button>
      </Tooltip>
      {#if ontogglefullscreen}
        <Tooltip label={fullscreen ? 'Exit fullscreen (F11)' : 'Fullscreen (F11)'}>
          <button
            type="button"
            class="step"
            aria-label={fullscreen ? 'Exit fullscreen' : 'Enter fullscreen'}
            aria-pressed={fullscreen}
            onclick={(event) => {
              releasePointerFocus(event);
              ontogglefullscreen();
            }}
          >
            {#if fullscreen}
              <CornersInIcon size={20} aria-hidden="true" />
            {:else}
              <CornersOutIcon size={20} aria-hidden="true" />
            {/if}
          </button>
        </Tooltip>
      {/if}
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
  {/if}
</div>

{#if relatedMenu.open}
  <ContextMenu {...relatedMenu.open} onclose={() => relatedMenu.close()} />
{/if}

<style>
  /* Fills the stage under the window's top bar: cover centred in the free column, panel docked right. */
  .now-playing-view {
    display: grid;
    grid-template-columns: minmax(0, 1fr) clamp(320px, 30%, 440px);
    gap: clamp(16px, 3vw, 40px);
    position: relative;
    height: calc(100dvh - var(--player-height) - var(--topbar-height) - var(--stage-inset));
    min-height: 320px;
    color: var(--color-ink);
  }

  .now-playing-view[data-dock-hidden] {
    grid-template-columns: minmax(0, 1fr);
  }

  .now-playing-view[data-fullscreen] {
    height: calc(100dvh - var(--stage-inset));
    padding-top: 16px;
    padding-bottom: 16px;
  }

  .now-playing-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .now-playing-corner-actions {
    position: absolute;
    top: 16px;
    right: 16px;
    z-index: 2;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px 6px;
    border-radius: 999px;
    background: rgb(14 13 18 / 0.45);
    backdrop-filter: blur(16px);
    box-shadow: inset 0 0 0 1px var(--color-edge);
  }

  .now-playing-sidebar-toggle {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 1;
  }

  .now-playing-dock {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    min-height: 0;
    padding: 16px 20px;
    border-radius: var(--radius-card);
    background: rgb(14 13 18 / 0.45);
    backdrop-filter: blur(20px);
    /* A hairline all round, so the rounded corners are drawn, not cut. */
    box-shadow: inset 0 0 0 1px var(--color-edge);
  }

  .now-playing-header {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    border-bottom: 1px solid var(--color-edge);
  }

  .now-playing-tabs {
    display: flex;
    gap: 14px;
  }

  .now-playing-tab {
    margin-bottom: -1px;
    padding: 8px 2px;
    border-bottom: 2px solid transparent;
    color: var(--color-ink-faint);
    font-family: var(--font-display);
    font-size: 1rem;
    font-weight: 700;
    white-space: nowrap;
    cursor: pointer;
  }

  .now-playing-tab:hover:not(:disabled) {
    color: var(--color-ink);
  }

  .now-playing-tab:disabled {
    cursor: default;
    opacity: 0.45;
  }

  .now-playing-tab[aria-selected='true'] {
    border-bottom-color: var(--color-lume);
    color: var(--color-lume-hi);
  }

  @media (max-width: 900px) {
    .now-playing-view {
      display: flex;
      flex-direction: column;
      height: auto;
    }

    .now-playing-dock {
      min-height: 420px;
    }
  }

  .now-playing-feature {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-width: 0;
    min-height: 0;
  }

  .now-playing-cover {
    position: relative;
    width: min(100%, 520px, calc(100dvh - var(--player-height) - var(--topbar-height) - 200px));
    min-width: 160px;
    aspect-ratio: 1;
    margin-bottom: 24px;
    overflow: hidden;
    border-radius: var(--radius-card);
    box-shadow:
      0 40px 80px -24px rgb(4 3 9 / 0.95),
      0 12px 32px -8px rgb(4 3 9 / 0.6),
      0 0 100px -24px color-mix(in oklab, var(--color-lume) 45%, transparent);
  }

  .now-playing-view[data-fullscreen] .now-playing-cover {
    width: min(100%, 480px, calc(100dvh - 330px));
  }

  .now-playing-view[data-fullscreen][data-dock-hidden] .now-playing-cover {
    width: min(100%, 540px, calc(100dvh - 320px));
  }

  .now-playing-view[data-fullscreen] .now-playing-title {
    font-size: 2.25rem;
  }

  .now-playing-cover-btn {
    display: block;
    padding: 0;
    cursor: pointer;
  }

  .now-playing-cover-btn:focus-visible {
    outline: 2px solid var(--color-lume-hi);
    outline-offset: 3px;
  }

  .now-playing-cover-icon {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgb(4 3 9 / 0.45);
    color: var(--color-ink);
    opacity: 0;
  }

  .now-playing-cover-btn:hover .now-playing-cover-icon,
  .now-playing-cover-btn:focus-visible .now-playing-cover-icon {
    opacity: 1;
  }

  @media (prefers-reduced-motion: no-preference) {
    .now-playing-cover-icon {
      transition: opacity var(--duration-hover) var(--ease-glide);
    }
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
    font-size: 1.75rem;
    font-weight: 700;
    text-align: center;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-shadow: 0 2px 16px rgb(4 3 9 / 0.6);
  }

  .now-playing-artists {
    width: 100%;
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
    flex: 1;
    min-height: 0;
    padding: 16px;
    border-radius: var(--radius-card);
    background: rgb(14 13 18 / 0.3);
  }

  .now-playing-more {
    padding: 10px 8px 4px;
    text-align: center;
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
    border-radius: var(--radius-row);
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
