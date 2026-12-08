<!-- The page behind a search hit: the songs of an album or playlist, or the
     popular songs and albums of an artist. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import type { Attachment } from 'svelte/attachments';
  import { SvelteMap } from 'svelte/reactivity';
  import ArrowLeftIcon from 'phosphor-svelte/lib/ArrowLeftIcon';
  import BroadcastIcon from 'phosphor-svelte/lib/BroadcastIcon';
  import ClockIcon from 'phosphor-svelte/lib/ClockIcon';
  import DotsThreeIcon from 'phosphor-svelte/lib/DotsThreeIcon';
  import MusicNotesIcon from 'phosphor-svelte/lib/MusicNotesIcon';
  import PlusIcon from 'phosphor-svelte/lib/PlusIcon';
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import ShuffleIcon from 'phosphor-svelte/lib/ShuffleIcon';
  import { placeholderArt } from '../lib/art';
  import CoverArt from '../lib/components/CoverArt.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import LikeButton from '../lib/components/LikeButton.svelte';
  import QueueButtons from '../lib/components/QueueButtons.svelte';
  import RadioButton from '../lib/components/RadioButton.svelte';
  import SourceBadge from '../lib/components/SourceBadge.svelte';
  import UnmatchedLabel from '../lib/components/UnmatchedLabel.svelte';
  import Card from '../lib/components/ui/Card.svelte';
  import ContextMenu from '../lib/components/ui/ContextMenu.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import { MenuState, type MenuItem } from '../lib/components/ui/menu.svelte';
  import RowActions from '../lib/components/ui/RowActions.svelte';
  import Shelf from '../lib/components/ui/Shelf.svelte';
  import Tooltip from '../lib/components/ui/Tooltip.svelte';
  import TrackIndex from '../lib/components/ui/TrackIndex.svelte';
  import TrackTitle from '../lib/components/ui/TrackTitle.svelte';
  import { releasePointerFocus } from '../lib/focus';
  import { countLabel, formatDuration, formatNumber, hitLabel, UNPLAYABLE } from '../lib/format';
  import type { QueuePlacement, TrackRow } from '../lib/ipc';
  import { usePageTint } from '../lib/pageTint.svelte';
  import { useNowPlaying } from '../lib/nowPlaying';
  import { usePlayback } from '../lib/playback';
  import { useRadio } from '../lib/radio';
  import { playableSources, SOURCE_NAMES } from '../lib/sources';
  import type { CatalogStore } from '../lib/stores/catalog.svelte';
  import type { LibraryStore } from '../lib/stores/library.svelte';
  import { HeaderTint } from '../lib/stores/headerTint.svelte';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import { rowRange } from '../lib/virtual';
  import { buildTrackMenuItems } from '../lib/trackMenu';

  interface Props {
    catalog: CatalogStore;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** The hit whose page this is. */
    id: string;
    /** Whether the Queue is shuffled, as Rust says. */
    shuffle: boolean;
    onshuffle: () => void;
    onplay: (trackId: string) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    onback: () => void;
    /** Opens Settings, where the accounts are. */
    onsettings: () => void;
  }

  let { catalog, library, playlists, id, shuffle, onshuffle, onplay, onqueue, onback, onsettings }: Props =
    $props();

  /** Only the page of this hit counts; an older one's answer may still be on its way. */
  const page = $derived(catalog.hitPage?.hit.id === id ? catalog.hitPage : null);

  // Rust holds what it asked the service; asking again for a held page sends nothing.
  $effect(() => {
    const opened = id;
    untrack(() => void catalog.loadHitPage(opened));
  });

  // Asks Rust which of the songs on show are liked.
  $effect(() => {
    if (page) void library.watch(page.tracks.map((track) => track.id));
  });

  /** The head of every page is tinted under its cover's colour, artist included. */
  const cover = $derived(page?.hit.hasArt ? page.hit.id : null);
  const headerTint = new HeaderTint((trackId) => library.artworkColor(trackId));
  const tint = $derived(headerTint.of(cover));
  usePageTint(() => (page ? { tone: placeholderArt(page.hit.title).tone, ...tint } : null));

  const line = $derived(
    page ? [...page.hit.by, page.hit.detail].filter(Boolean).join(' · ') : '',
  );

  const ready = $derived(page?.status === 'ready');
  /** The songs the page lists. Empty until they are here. */
  const tracks = $derived(page && ready ? page.tracks : []);
  const artist = $derived(page?.hit.kind === 'artist');

  /** The accent play button starts the page's top playable song. */
  const firstPlayable = $derived(tracks.find((track) => playable(track)));

  /** The colour and the buttons of a row's tail. */
  const connected = usePlayback();
  const radio = useRadio();
  const nowPlaying = useNowPlaying();
  const now = $derived(nowPlaying());
  /** How wide the last column is: the most buttons a row can have, and the length. */
  const endWidth = $derived(56 + 30 * (1 + 2 + (radio ? 1 : 0) + 1));

  /** A song waiting for its match plays only on the Spotify playback account. */
  function waiting(track: TrackRow): boolean {
    return track.unmatched === true && !connected();
  }

  function playable(track: TrackRow): boolean {
    return !waiting(track) && !track.unplayable;
  }

  /** Whether a row is the current song, and whether it moves. */
  function currentOf(track: TrackRow): 'playing' | 'paused' | undefined {
    return now?.trackId === track.id ? (now.playing ? 'playing' : 'paused') : undefined;
  }

  /** An artist page opens with its five popular songs; the list grows to ten. */
  const POPULAR = 5;
  const POPULAR_ALL = 10;
  let popularOpen = $state(false);
  /** The songs an artist page's Popular list shows. */
  const topTracks = $derived(
    artist && ready ? tracks.slice(0, popularOpen ? POPULAR_ALL : POPULAR) : [],
  );

  /** How many of the artist's albums a page shows. */
  const DISC_MAX = 12;

  interface Disc {
    name: string;
    /** The album's first song stands in for its cover. */
    track: TrackRow;
    /** How many songs on the page are on it. */
    count: number;
  }

  /** The artist's albums under Popular, from the songs the page lists. */
  const discs = $derived.by(() => {
    if (!artist || !ready) return [];
    const found = new SvelteMap<string, Disc>();
    for (const track of tracks) {
      const name = track.album;
      if (!name) continue;
      const disc = found.get(name);
      if (disc) disc.count += 1;
      else found.set(name, { name, track, count: 1 });
    }
    return [...found.values()].slice(0, DISC_MAX);
  });

  const menu = new MenuState();
  const trackMenu = new MenuState();
  const hasMore = $derived(Boolean(radio && firstPlayable));

  /** The one album- or artist-level more: a radio from this page's top playable song. */
  function openMenu(event: MouseEvent) {
    if (!firstPlayable || !page || !radio) return;
    const items: MenuItem[] = [
      {
        label: `Start radio from ${firstPlayable.title}`,
        Icon: BroadcastIcon,
        onselect: () => void radio(firstPlayable.id),
      },
    ];
    menu.show(event, page.hit.title, items);
  }

  const ROW_HEIGHT = 56;
  const OVERSCAN = 8;

  let scrolled = $state.raw(0);
  let viewport = $state.raw(0);
  let stuck = $state.raw(false);
  let head = $state<HTMLElement>();

  const range = $derived(
    rowRange({
      scrolled,
      viewport,
      rowHeight: ROW_HEIGHT,
      total: artist ? 0 : tracks.length,
      overscan: OVERSCAN,
    }),
  );
  const visiblePositions = $derived(
    Array.from({ length: range.end - range.start }, (_, at) => range.start + at),
  );

  /** Follows how much of the album/playlist table is in view. */
  const follow: Attachment<HTMLElement> = (list) => {
    const scroller = list.closest<HTMLElement>('[data-scroller]');
    if (!scroller) return;

    const measure = () => {
      const { top } = scroller.getBoundingClientRect();
      scrolled = top - list.getBoundingClientRect().top;
      viewport = scroller.clientHeight;
      stuck =
        head !== undefined &&
        head.getBoundingClientRect().top - top < (parseFloat(getComputedStyle(head).top) || 0) + 1;
    };
    scroller.addEventListener('scroll', measure, { passive: true });
    const resizes = new ResizeObserver(measure);
    resizes.observe(scroller);

    return () => {
      scroller.removeEventListener('scroll', measure);
      resizes.disconnect();
    };
  };
</script>

<div class="page">
  <button type="button" class="chip" onclick={onback}>
    <ArrowLeftIcon size={16} aria-hidden="true" />
    <span class="ml-2">Back to search</span>
  </button>

  {#if page}
    <!-- The backdrop takes the dominant colour of the cover. -->
    <header
      class="hero mt-2"
      data-tone={placeholderArt(page.hit.title).tone}
      style:--glow={tint?.glow}
      style:--ground={tint?.ground}
    >
      <div class="cover {artist ? 'hit-cover-round' : ''}">
        <CoverArt
          title={page.hit.title}
          trackId={cover}
          size={300}
          onpicture={(trackId) => void headerTint.pictureLoaded(trackId)}
        />
      </div>
      <div class="min-w-0 flex-1">
        <p class="hero-label">
          {hitLabel(page.hit.kind)}
        </p>
        <h1
          class="page-title playlist-title"
          data-long={page.hit.title.length > 22 || undefined}
          title={page.hit.title}
        >
          {page.hit.title}
        </h1>
        <p class="hero-meta text-ink-soft mt-3 flex flex-wrap items-center gap-x-2 gap-y-1 tabular-nums">
          {#if line}
            <span class="whitespace-nowrap">{line}</span>
          {/if}
          {#if ready}
            {#if line}
              <span aria-hidden="true">·</span>
            {/if}
            <span class="whitespace-nowrap">
              {countLabel(tracks.length, 'song', 'songs')}
            </span>
          {/if}
        </p>
      </div>
    </header>

    {#if tracks.length}
      <div class="hero-actions">
        <Tooltip label="Play">
          <IconButton
            label="Play {page.hit.title}"
            variant="accent"
            size="lg"
            class="hero-play"
            disabled={!firstPlayable}
            onclick={() => firstPlayable && void onplay(firstPlayable.id)}
          >
            <PlayIcon size={24} weight="fill" aria-hidden="true" />
          </IconButton>
        </Tooltip>
        <Tooltip label={shuffle ? 'Turn shuffle off' : 'Turn shuffle on'}>
          <IconButton label="Shuffle" size="lg" aria-pressed={shuffle} onclick={onshuffle}>
            <ShuffleIcon size={28} aria-hidden="true" />
          </IconButton>
        </Tooltip>
        {#if hasMore}
          <Tooltip label="More">
            <IconButton
              label="More options for {page.hit.title}"
              size="lg"
              aria-haspopup="menu"
              onclick={openMenu}
            >
              <DotsThreeIcon size={32} weight="bold" aria-hidden="true" />
            </IconButton>
          </Tooltip>
        {/if}
      </div>
      {#if menu.open}
        <ContextMenu {...menu.open} onclose={() => menu.close()} />
      {/if}
    {/if}
  {/if}

  <div aria-live="polite">
    {#if !page || page.status === 'loading'}
      <EmptyState Icon={MusicNotesIcon} title="Loading the songs…">This takes a moment.</EmptyState>
    {:else if page.status === 'empty'}
      <EmptyState Icon={MusicNotesIcon} title="No songs here">
        YouTube Music lists no songs on this page.
      </EmptyState>
    {:else if page.status === 'offline'}
      <EmptyState Icon={MusicNotesIcon} title="Could not reach YouTube Music">
        Check your internet connection.
        <br />
        <button type="button" class="chip mt-4" onclick={() => void catalog.loadHitPage(id, true)}>
          Try again
        </button>
      </EmptyState>
    {:else if page.status === 'unexpected'}
      <EmptyState Icon={MusicNotesIcon} title="YouTube Music gave an unexpected answer">
        Three in a row pause YouTube Music.
        <br />
        <button type="button" class="chip mt-4" onclick={() => void catalog.loadHitPage(id, true)}>
          Try again
        </button>
      </EmptyState>
    {:else if page.status === 'blocked'}
      <EmptyState Icon={MusicNotesIcon} title="YouTube Music is not asked right now">
        Settings says why.
        <br />
        <button type="button" class="chip mt-4" onclick={onsettings}>Open Settings</button>
        <button type="button" class="chip mt-4" onclick={() => void catalog.loadHitPage(id, true)}>
          Try again
        </button>
      </EmptyState>
    {/if}
  </div>

  {#if artist && ready}
    <section class="hit-list" aria-labelledby="hit-popular">
      <h2 id="hit-popular" class="hit-list-head">Popular</h2>
      <div class="hit-rows" role="table" aria-labelledby="hit-popular" style:--end="{endWidth}px">
        <div class="hit-rowgroup" role="rowgroup">
          {#each topTracks as track, position (track.id)}
            {@const waitingFlag = waiting(track)}
            {@const rowPlayable = playable(track)}
            {@const current = currentOf(track)}
            <div
              class="hit-line hit-track"
              role="row"
              aria-rowindex={position + 1}
              aria-current={current ? 'true' : undefined}
              data-track-row
              data-unmatched={waitingFlag || undefined}
              data-unplayable={track.unplayable}
              {...trackMenu.handler(track.title, () => buildTrackMenuItems({
                track,
                playable: rowPlayable,
                connected: connected(),
                onqueue: onqueue ? (placement) => onqueue(track.id, placement, track.title) : undefined,
                onadd: () => playlists.choose({ trackId: track.id, title: track.title }),
                radio,
                isLiked: library.isLiked(track.id),
                onlike: () => library.toggle(track.id),
                onplay: () => onplay(track.id),
              }))}
            >
              <span class="track-number" role="cell">
                <TrackIndex number={formatNumber(position + 1)} {current} playable={rowPlayable} />
              </span>
              <span class="track-main" role="cell">
                <span class="track-cover">
                  <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
                </span>
                <span
                  class="min-w-0"
                  data-unmatched={waitingFlag || undefined}
                  data-unplayable={track.unplayable}
                >
                  <TrackTitle
                    title={track.title}
                    playing={current !== undefined}
                    metaTitle={track.artists.join(', ')}
                  >
                    {#if waitingFlag}<UnmatchedLabel /> ·
                    {:else if track.unplayable}
                      <span class="font-semibold">{UNPLAYABLE[track.unplayable]}</span> ·
                    {/if}{track.artists.join(', ')}
                  </TrackTitle>
                </span>
                {#if rowPlayable}
                  <!-- Lies over the whole row. -->
                  <button
                    type="button"
                    class="row-play"
                    aria-label="Play {track.title} by {track.artists.join(', ')}"
                    onclick={(event) => {
                      releasePointerFocus(event);
                      void onplay(track.id);
                    }}
                  ></button>
                {/if}
              </span>
              <span class="track-end" role="cell">
                <RowActions>
                  {#if rowPlayable}
                    <QueueButtons
                      title={track.title}
                      onqueue={(placement) => onqueue(track.id, placement, track.title)}
                    />
                    {#if radio}
                      <RadioButton title={track.title} onstart={() => void radio(track.id)} />
                    {/if}
                  {/if}
                  <button
                    type="button"
                    class="row-action"
                    aria-label="Add {track.title} to a playlist"
                    title="Add to playlist"
                    onclick={(event) => {
                      releasePointerFocus(event);
                      playlists.choose({ trackId: track.id, title: track.title });
                    }}
                  >
                    <PlusIcon size={18} aria-hidden="true" />
                  </button>
                  <!-- Last, so a liked song's heart stands beside its length. -->
                  <LikeButton
                    liked={library.isLiked(track.id)}
                    title={track.title}
                    ontoggle={() => void library.toggle(track.id)}
                  />
                </RowActions>
                <span class="track-time">
                  {track.durationMs > 0 ? formatDuration(track.durationMs) : ''}
                </span>
              </span>
            </div>
          {/each}
        </div>
      </div>
      {#if tracks.length > POPULAR}
        <button
          type="button"
          class="hit-toggle"
          aria-expanded={popularOpen ? 'true' : 'false'}
          aria-label={popularOpen ? 'Show less popular songs' : 'Show more popular songs'}
          onclick={() => (popularOpen = !popularOpen)}
        >
          {popularOpen ? 'Show less' : 'Show more'}
        </button>
      {/if}
    </section>
  {/if}

  {#if ready && !artist}
    <section class="hit-list" aria-labelledby="hit-songs">
      <h2 id="hit-songs" class="sr-only">Songs</h2>
      <div class="hit-table" role="table" aria-labelledby="hit-songs" style:--end="{endWidth}px">
        <div
          class="hit-rowgroup hit-head-wrap"
          role="rowgroup"
          data-stuck={stuck || undefined}
          bind:this={head}
        >
          <div class="hit-line hit-row-head" role="row" aria-rowindex="1">
            <span class="track-number" role="columnheader">#</span>
            <span role="columnheader">Title</span>
            <span class="track-album" role="columnheader">Album</span>
            <span class="track-source" role="columnheader"><span class="sr-only">Source</span></span>
            <span class="track-end" role="columnheader">
              <ClockIcon size={16} aria-hidden="true" />
              <span class="sr-only">Duration</span>
            </span>
          </div>
        </div>
        <div
          class="hit-rowgroup hit-body"
          role="rowgroup"
          style:height="{tracks.length * ROW_HEIGHT}px"
          {@attach follow}
        >
          {#each visiblePositions as position (tracks[position].id)}
            {@const track = tracks[position]}
            {@const waitingFlag = waiting(track)}
            {@const rowPlayable = playable(track)}
            {@const choosable = rowPlayable ? playableSources(track, connected()) : []}
            {@const current = currentOf(track)}
            <div
              class="hit-line hit-track hit-track-virtual"
              role="row"
              aria-rowindex={position + 2}
              aria-current={current ? 'true' : undefined}
              data-track-row
              data-unmatched={waitingFlag || undefined}
              data-unplayable={track.unplayable}
              style:transform="translateY({position * ROW_HEIGHT}px)"
              {...trackMenu.handler(track.title, () => buildTrackMenuItems({
                track,
                playable: rowPlayable,
                connected: connected(),
                onqueue: onqueue ? (placement) => onqueue(track.id, placement, track.title) : undefined,
                onadd: () => playlists.choose({ trackId: track.id, title: track.title }),
                radio,
                isLiked: library.isLiked(track.id),
                onlike: () => library.toggle(track.id),
                onplay: () => onplay(track.id),
              }))}
            >
              <span class="track-number" role="cell">
                <TrackIndex number={formatNumber(position + 1)} {current} playable={rowPlayable} />
              </span>
              <span class="track-main" role="cell">
                <span class="track-cover">
                  <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
                </span>
                <span
                  class="min-w-0"
                  data-unmatched={waitingFlag || undefined}
                  data-unplayable={track.unplayable}
                >
                  <TrackTitle
                    title={track.title}
                    playing={current !== undefined}
                    metaTitle={track.artists.join(', ')}
                  >
                    {#if waitingFlag}<UnmatchedLabel /> ·
                    {:else if track.unplayable}
                      <span class="font-semibold">{UNPLAYABLE[track.unplayable]}</span> ·
                    {/if}{track.artists.join(', ')}
                  </TrackTitle>
                </span>
                {#if rowPlayable}
                  <!-- Lies over the whole row. -->
                  <button
                    type="button"
                    class="row-play"
                    aria-label="Play {track.title} by {track.artists.join(', ')}"
                    onclick={(event) => {
                      releasePointerFocus(event);
                      void onplay(track.id);
                    }}
                  ></button>
                {/if}
              </span>
              <span class="track-album text-ink-faint truncate" role="cell" title={track.album ?? ''}>
                {track.album ?? ''}
              </span>
              <span class="track-source" role="cell">
                {#each track.sources as tag (tag.source)}
                  {#if choosable.length > 1 && choosable.includes(tag)}
                    <button
                      type="button"
                      class="source-choice"
                      aria-label="Play {track.title} on {SOURCE_NAMES[tag.source]}"
                      onclick={(event) => {
                        event.stopPropagation();
                        releasePointerFocus(event);
                        void onplay(track.id);
                      }}
                    >
                      <SourceBadge source={tag.source} badge={tag.badge} />
                    </button>
                  {:else}
                    <SourceBadge source={tag.source} badge={tag.badge} />
                  {/if}
                {/each}
              </span>
              <span class="track-end" role="cell">
                <RowActions>
                  {#if rowPlayable}
                    <QueueButtons
                      title={track.title}
                      onqueue={(placement) => onqueue(track.id, placement, track.title)}
                    />
                    {#if radio}
                      <RadioButton title={track.title} onstart={() => void radio(track.id)} />
                    {/if}
                  {/if}
                  <button
                    type="button"
                    class="row-action"
                    aria-label="Add {track.title} to a playlist"
                    title="Add to playlist"
                    onclick={(event) => {
                      releasePointerFocus(event);
                      playlists.choose({ trackId: track.id, title: track.title });
                    }}
                  >
                    <PlusIcon size={18} aria-hidden="true" />
                  </button>
                  <!-- Last, so a liked song's heart stands beside its length. -->
                  <LikeButton
                    liked={library.isLiked(track.id)}
                    title={track.title}
                    ontoggle={() => void library.toggle(track.id)}
                  />
                </RowActions>
                <span class="track-time">
                  {track.durationMs > 0 ? formatDuration(track.durationMs) : ''}
                </span>
              </span>
            </div>
          {/each}
        </div>
      </div>
    </section>
  {/if}

  {#if discs.length}
    <div class="hit-list">
      <Shelf title="Discography">
        {#each discs as disc (disc.name)}
          {@const discPlayable = playable(disc.track)}
          <li class="min-w-0">
            <Card
              title={disc.name}
              label="Play {disc.name}"
              off={!discPlayable}
              onplay={discPlayable ? () => void onplay(disc.track.id) : undefined}
            >
              {#snippet cover()}
                <CoverArt
                  title={disc.name}
                  trackId={disc.track.hasArt ? disc.track.id : null}
                  size={300}
                />
              {/snippet}
              {#snippet subtitle()}
                <span class="min-w-0 truncate">{countLabel(disc.count, 'track', 'tracks')}</span>
              {/snippet}
            </Card>
          </li>
        {/each}
      </Shelf>
    </div>
  {/if}
  {#if trackMenu.open}
    <ContextMenu {...trackMenu.open} onclose={() => trackMenu.close()} />
  {/if}
</div>

<style>
  /* The covers of an artist head are round. */
  .hit-cover-round :global(.art) {
    border-radius: 999px;
  }

  /* The sections under the head step down in the page's rhythm. */
  .hit-list {
    margin-top: 24px;
  }

  .hit-list-head {
    min-width: 0;
    margin: 0 0 4px;
    font-size: var(--text-meta);
    font-weight: 600;
    color: var(--color-ink-soft);
  }

  @media (prefers-reduced-motion: no-preference) {
    .hit-toggle {
      transition: color var(--duration-hover) var(--ease-glide);
    }
  }

  .hit-toggle {
    margin-top: 8px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--color-ink-soft);
    font: inherit;
    font-size: var(--text-meta);
    font-weight: 600;
    text-align: left;
    cursor: pointer;
    white-space: nowrap;
  }

  .hit-toggle:hover {
    color: var(--color-ink);
  }

  .hit-rows,
  .hit-table {
    container-type: inline-size;
  }

  .hit-line {
    display: grid;
    align-items: center;
    column-gap: 16px;
    padding-right: 8px;
  }

  /* The popular list reads slim; the table names the album and the source. */
  .hit-rows .hit-line {
    grid-template-columns: 40px minmax(0, 1fr) var(--end);
  }

  .hit-table .hit-line {
    grid-template-columns: 40px minmax(0, 1.6fr) minmax(0, 1fr) 64px var(--end);
  }

  .hit-track {
    position: relative;
    padding-block: 7px;
  }

  .hit-track :global(.row-action),
  .hit-track :global(.like) {
    width: 28px;
    height: 28px;
  }

  .hit-body {
    position: relative;
  }

  .hit-track-virtual {
    position: absolute;
    left: 0;
    right: 0;
    height: 56px;
  }

  .hit-head-wrap {
    position: sticky;
    top: var(--topbar-height);
    z-index: 2;
    margin-inline: calc(-1 * var(--page-pad));
    padding-inline: var(--page-pad);
  }

  .hit-head-wrap[data-stuck] {
    background: var(--color-deck);
  }

  /* The whole row lights up, so the play ring over it adds nothing of its own. */
  .hit-track:is(:hover, :focus-within) {
    background: var(--color-raise);
    border-radius: var(--radius-row);
  }

  .hit-track .row-play:hover {
    background: transparent;
  }

  /* A song that cannot be played yet reads as switched off. */
  .hit-track[data-unmatched],
  .hit-track[data-unplayable] {
    color: var(--color-ink-faint);
  }

  .hit-track[data-unmatched] .track-cover,
  .hit-track[data-unplayable] .track-cover {
    opacity: 0.5;
  }

  .hit-row-head {
    color: var(--color-ink-faint);
    font-size: var(--text-table);
    font-weight: 600;
    user-select: none;
  }

  .hit-table .hit-row-head.hit-line {
    height: 40px;
    box-shadow: 0 1px 0 var(--color-edge);
  }

  /* The table bleeds to the edges of the view, like the header. */
  .hit-table {
    margin-inline: calc(-1 * var(--page-pad));
    padding-inline: var(--page-pad);
  }

  @container (max-width: 599px) {
    .hit-table .hit-line {
      grid-template-columns: 40px minmax(0, 1fr) 64px var(--end);
    }

    .hit-table .hit-line .track-album {
      display: none;
    }
  }

  @container (max-width: 499px) {
    .hit-table .hit-line {
      grid-template-columns: 40px minmax(0, 1fr) var(--end);
      column-gap: 8px;
    }

    .hit-table .hit-line .track-source,
    .hit-table .hit-line .track-cover {
      display: none;
    }
  }
</style>
