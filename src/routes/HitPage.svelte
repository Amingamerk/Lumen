<!-- The page behind a search hit: the songs of an album or playlist, or the
     popular songs and albums of an artist. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import ArrowLeftIcon from 'phosphor-svelte/lib/ArrowLeftIcon';
  import BroadcastIcon from 'phosphor-svelte/lib/BroadcastIcon';
  import DotsThreeIcon from 'phosphor-svelte/lib/DotsThreeIcon';
  import MusicNotesIcon from 'phosphor-svelte/lib/MusicNotesIcon';
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import ShuffleIcon from 'phosphor-svelte/lib/ShuffleIcon';
  import { placeholderArt } from '../lib/art';
  import CoverArt from '../lib/components/CoverArt.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Card from '../lib/components/ui/Card.svelte';
  import ContextMenu from '../lib/components/ui/ContextMenu.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import { MenuState, type MenuItem } from '../lib/components/ui/menu.svelte';
  import Shelf from '../lib/components/ui/Shelf.svelte';
  import Tooltip from '../lib/components/ui/Tooltip.svelte';
  import TrackTable from '../lib/components/TrackTable.svelte';
  import { countLabel, hitLabel } from '../lib/format';
  import type { QueuePlacement, SourceKind, TrackRow } from '../lib/ipc';
  import { usePageTint } from '../lib/pageTint.svelte';
  import { usePlayback } from '../lib/playback';
  import { useRadio } from '../lib/radio';
  import type { CatalogStore } from '../lib/stores/catalog.svelte';
  import type { LibraryStore } from '../lib/stores/library.svelte';
  import { HeaderTint } from '../lib/stores/headerTint.svelte';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import { trackList } from '../lib/stores/trackWindow.svelte';

  interface Props {
    catalog: CatalogStore;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** The hit whose page this is. */
    id: string;
    /** Whether the Queue is shuffled, as Rust says. */
    shuffle: boolean;
    onshuffle: () => void;
    /** Plays the song at `position` among the page's songs, or among those of `album`. */
    onplay: (position: number, trackId: string, source?: SourceKind, album?: string) => void;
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
  const firstPlayableIndex = $derived(tracks.findIndex((track) => playable(track)));
  const firstPlayable = $derived(firstPlayableIndex >= 0 ? tracks[firstPlayableIndex] : undefined);

  /** Whether the Spotify playback account is connected, and the radio a row may start. */
  const connected = usePlayback();
  const radio = useRadio();

  /** A song waiting for its match plays only on the Spotify playback account. */
  function waiting(track: TrackRow): boolean {
    return track.unmatched === true && !connected();
  }

  function playable(track: TrackRow): boolean {
    return !waiting(track) && !track.unplayable;
  }

  /** An artist page opens with its five popular songs; the list grows to ten. */
  const POPULAR = 5;
  const POPULAR_ALL = 10;
  let popularOpen = $state(false);
  /** The songs an artist page's Popular list shows. */
  const topTracks = $derived(
    artist && ready ? tracks.slice(0, popularOpen ? POPULAR_ALL : POPULAR) : [],
  );
  const popularList = $derived(trackList(topTracks));
  /** The songs of an album or playlist page, for the shared table. */
  const listed = $derived(trackList(tracks));

  /** How many of the artist's albums a page shows. */
  const DISC_MAX = 12;

  interface Disc {
    name: string;
    /** The album's first song stands in for its cover. */
    track: TrackRow;
    /** How many songs on the page are on it. */
    count: number;
    /** Where playing the album starts: its first playable song, counted among its own songs. */
    play: { position: number; track: TrackRow } | null;
  }

  /** The artist's albums under Popular, from the songs the page lists. */
  const discs = $derived.by(() => {
    if (!artist || !ready) return [];
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- local accumulator inside $derived.by
    const found = new Map<string, Disc>();
    for (const track of tracks) {
      const name = track.album;
      if (!name) continue;
      let disc = found.get(name);
      if (!disc) found.set(name, (disc = { name, track, count: 0, play: null }));
      if (!disc.play && playable(track)) disc.play = { position: disc.count, track };
      disc.count += 1;
    }
    return [...found.values()].slice(0, DISC_MAX);
  });

  const menu = new MenuState();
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
            onclick={() => firstPlayable && onplay(firstPlayableIndex, firstPlayable.id)}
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
        {#snippet actions()}
          <button type="button" class="chip" onclick={() => void catalog.loadHitPage(id, true)}>
            Try again
          </button>
        {/snippet}
      </EmptyState>
    {:else if page.status === 'unexpected'}
      <EmptyState Icon={MusicNotesIcon} title="YouTube Music gave an unexpected answer">
        Three in a row pause YouTube Music.
        {#snippet actions()}
          <button type="button" class="chip" onclick={() => void catalog.loadHitPage(id, true)}>
            Try again
          </button>
        {/snippet}
      </EmptyState>
    {:else if page.status === 'blocked'}
      <EmptyState Icon={MusicNotesIcon} title="YouTube Music is not asked right now">
        Settings says why.
        {#snippet actions()}
          <button type="button" class="chip" onclick={onsettings}>Open Settings</button>
          <button type="button" class="chip" onclick={() => void catalog.loadHitPage(id, true)}>
            Try again
          </button>
        {/snippet}
      </EmptyState>
    {/if}
  </div>

  {#if artist && ready}
    <section class="hit-list" aria-labelledby="hit-popular">
      <h2 id="hit-popular" class="hit-list-head">Popular</h2>
      <TrackTable
        tracks={popularList}
        labelledby="hit-popular"
        compact
        onplay={(position, source) => {
          const row = topTracks[position];
          if (row) onplay(position, row.id, source);
        }}
        liked={(trackId) => library.isLiked(trackId)}
        onlike={(trackId) => void library.toggle(trackId)}
        onadd={(track) => playlists.choose({ trackId: track.id, title: track.title })}
        bySource={false}
        {onqueue}
      />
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
      <TrackTable
        tracks={listed}
        labelledby="hit-songs"
        onplay={(position, source) => {
          const row = tracks[position];
          if (row) onplay(position, row.id, source);
        }}
        liked={(trackId) => library.isLiked(trackId)}
        onlike={(trackId) => void library.toggle(trackId)}
        onadd={(track) => playlists.choose({ trackId: track.id, title: track.title })}
        bySource={false}
        {onqueue}
      />
    </section>
  {/if}

  {#if discs.length}
    <div class="hit-list">
      <Shelf title="Discography">
        {#each discs as disc (disc.name)}
          {@const play = disc.play}
          <li class="min-w-0">
            <Card
              title={disc.name}
              label="Play {disc.name}"
              off={!play}
              onplay={play ? () => onplay(play.position, play.track.id, undefined, disc.name) : undefined}
            >
              {#snippet cover()}
                <CoverArt
                  title={disc.name}
                  trackId={disc.track.hasArt ? disc.track.id : null}
                  size={300}
                />
              {/snippet}
              {#snippet subtitle()}
                <span class="min-w-0 truncate">{countLabel(disc.count, 'song', 'songs')}</span>
              {/snippet}
            </Card>
          </li>
        {/each}
      </Shelf>
    </div>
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
</style>
