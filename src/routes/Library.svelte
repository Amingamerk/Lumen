<!--
  The library page: a grid (or list) of the whole library - the liked lists up
  front as tinted tiles, then the playlists, then the artists - with the
  YouTube Music, SoundCloud and Spotify imports behind their source chips, and
  the songs themselves a tap away from a tile or a chip.
-->
<script lang="ts">
  import BooksIcon from '../lib/icons/BooksIcon.svelte';
  import HeartIcon from '../lib/icons/HeartIcon.svelte';
  import ClockCounterClockwiseIcon from '../lib/icons/ClockCounterClockwiseIcon.svelte';
  import WarningCircleIcon from '../lib/icons/WarningCircleIcon.svelte';
  import XIcon from '../lib/icons/XIcon.svelte';
  import { untrack, type ComponentProps } from 'svelte';
  import LibraryGrid from '../lib/components/library/LibraryGrid.svelte';
  import LibraryToolbar, {
    type LibraryKind,
    type LibraryViewMode,
  } from '../lib/components/library/LibraryToolbar.svelte';
  import LibraryUpdates from '../lib/components/LibraryUpdates.svelte';
  import ListeningStatsView from '../lib/components/ListeningStatsView.svelte';
  import ReviewMatches from '../lib/components/ReviewMatches.svelte';
  import ServiceImport from '../lib/components/ServiceImport.svelte';
  import SpotifyImport from '../lib/components/SpotifyImport.svelte';
  import TrackTable from '../lib/components/TrackTable.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import FilterBox from '../lib/components/FilterBox.svelte';
  import NothingMatches from '../lib/components/NothingMatches.svelte';
  import { escapeCloses, useDismissals } from '../lib/dismissed.svelte';
  import { countLabel } from '../lib/format';
  import { useKeptView } from '../lib/pageMemory';
  import type {
    AccountStatus,
    LibraryArtist,
    QueuePlacement,
    SoundcloudStatus,
    SourceKind,
  } from '../lib/ipc';
  import { SOURCE_NAMES } from '../lib/sources';
  import {
    artistItems,
    likedItems,
    playlistItems,
    sortItems,
    type LibraryItem,
    type LibrarySort,
    type LikedItem,
  } from '../lib/libraryItems';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import type { SoundcloudImportStore } from '../lib/stores/soundcloudImport.svelte';
  import type { SpotifyStore } from '../lib/stores/spotify.svelte';
  import type { YoutubeImportStore } from '../lib/stores/youtubeImport.svelte';
  import type { LibraryPart, LibraryStore } from '../lib/stores/library.svelte';
  import { ListFilter } from '../lib/stores/listFilter.svelte';
  import { successiveWindows } from '../lib/stores/trackWindow.svelte';

  interface Props {
    playlists: PlaylistsStore;
    library: LibraryStore;
    spotify: SpotifyStore;
    soundcloudImport: SoundcloudImportStore;
    youtubeImport: YoutubeImportStore;
    /** The YouTube Music sign-in. */
    account: AccountStatus | null;
    /** The SoundCloud sign-in and its gate. */
    soundcloud: SoundcloudStatus | null;
    /** The artists of the songs kept; `null` until asked for. */
    artists: LibraryArtist[] | null;
    /** Asks for the artists, while they are on show. */
    onwantartists: () => void;
    /** Searches this artist, as the panel does. */
    onartist: (name: string) => void;
    onopen: (id: string) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens Settings, where the accounts are. */
    onsettings: () => void;
  }

  let {
    playlists,
    library,
    spotify,
    soundcloudImport,
    youtubeImport,
    account,
    soundcloud,
    artists,
    onwantartists,
    onartist,
    onopen,
    onqueue,
    onsettings,
  }: Props = $props();

  /** A tab of songs Rust's other pages sent us to. */
  type Special = 'recent' | 'review' | null;

  // The Library tab chosen elsewhere, mapped onto the chips. Typing in the
  // chips moves the page itself, so only outside updates land here.
  const PART_STARTS: Record<
    LibraryPart,
    { kind: LibraryKind; source: SourceKind | null; special: Special }
  > = {
    collections: { kind: 'all', source: null, special: null },
    liked: { kind: 'liked', source: null, special: null },
    recent: { kind: 'all', source: null, special: 'recent' },
    stats: { kind: 'stats', source: null, special: null },
    review: { kind: 'all', source: null, special: 'review' },
    spotify: { kind: 'liked', source: 'spotify', special: null },
    soundcloud: { kind: 'liked', source: 'soundcloud', special: null },
    youtube: { kind: 'liked', source: 'youtube', special: null },
  };

  /** What going back to this page brings again. */
  interface KeptView {
    kind: LibraryKind;
    source: SourceKind | null;
    special: Special;
    sort: LibrarySort;
    view: LibraryViewMode;
  }

  const { kept, keep } = useKeptView<KeptView>();
  let kind = $state<LibraryKind>(kept?.kind ?? 'all');
  let source = $state<SourceKind | null>(kept?.source ?? null);
  let special = $state<Special>(kept?.special ?? null);

  /** The tab Rust's other pages land us on is the page, before the first paint. */
  $effect.pre(() => {
    const part = library.part;
    if (part === 'collections') return;
    const moved = PART_STARTS[part];
    kind = moved.kind;
    source = moved.source;
    special = moved.special;
    untrack(() => library.go('collections'));
  });

  let sort = $state<LibrarySort>(kept?.sort ?? 'newest');
  let view = $state<LibraryViewMode>(kept?.view ?? 'grid');
  $effect(() => keep({ kind, source, special, sort, view }));

  function pickKind(next: LibraryKind) {
    kind = next;
    if (next === 'stats') source = null;
    special = null;
  }

  function pickSource(next: SourceKind | null) {
    source = next;
    special = null;
  }

  function openReview() {
    special = 'review';
  }

  const summary = $derived(library.summary);
  const likedCounts = $derived({
    lumen: summary?.likedCount ?? 0,
    spotify: spotify.status?.imported ?? 0,
    soundcloud: soundcloudImport.status?.imported ?? 0,
    youtube: youtubeImport.status?.imported ?? 0,
  });

  // Each section's tiles, as Rust lists them and the chips leave of them.
  const bySource = <T extends LibraryItem>(items: T[], picked: SourceKind | null): T[] =>
    picked === null ? items : items.filter((item) => item.sources.includes(picked));

  /**
   * The liked lists pinned in front of everything else. Under "Liked songs"
   * with no source they are the imported ones: Lumen's own is the table below.
   */
  const shownLiked = $derived.by(() => {
    if (kind === 'all') return bySource(likedItems(likedCounts), source);
    if (kind === 'liked' && source === null)
      return likedItems(likedCounts).filter((item) => item.from !== null);
    return [];
  });
  const shownPlaylists = $derived(
    kind === 'all' || kind === 'playlists'
      ? bySource(sortItems(playlistItems(playlists.playlists ?? []), sort), source)
      : [],
  );
  const shownArtists = $derived(
    kind === 'all' || kind === 'artists'
      ? // Artists have no date to be recent by: they read by name unless sorted by songs.
        bySource(sortItems(artistItems(artists ?? []), sort === 'songs' ? sort : 'name'), source)
      : [],
  );

  // Artists are asked for only while on show, and again when the songs kept
  // or the filter change.
  $effect(() => {
    if (kind !== 'artists' && kind !== 'all') return;
    void [playlists.playlists, likedCounts, kind, source];
    untrack(() => onwantartists());
  });

  // A new window whenever a like or a play changes what the list holds.
  const nextLiked = successiveWindows();
  const liked = $derived.by(() => {
    void library.revision;
    return nextLiked((total) => library.likedWindow(total));
  });
  const nextRecent = successiveWindows();
  const recent = $derived.by(() => {
    void library.revision;
    return nextRecent((total) => library.recentWindow(total));
  });

  /** Whether Lumen's own liked songs are listed, which have a filter box. */
  const likedListed = $derived(
    kind === 'liked' && source === null && special === null && Boolean(summary?.likedCount),
  );
  const likedFilter = new ListFilter({
    list: () => (likedListed ? 'liked' : ''),
    present: () => likedListed,
    follow: () => void library.revision,
    load: (_, text) => library.findLiked(text),
  });

  /** What to say of an empty browse, while there is nothing to say yet too. */
  const emptyMessage = $derived.by<string | null>(() => {
    if (kind === 'stats') return null;
    if (kind === 'artists' && artists === null) return null;
    if (shownArtists.length || shownLiked.length || shownPlaylists.length) return null;
    // A source's liked songs have their own header and empty state.
    if (kind === 'liked') return null;
    const from = source ? ` from ${SOURCE_NAMES[source]}` : '';
    if (kind === 'playlists') return `No playlists${from} yet`;
    if (kind === 'artists') return `No artists${from} yet`;
    return source ? `Nothing${from} yet` : 'Your library is empty';
  });

  // A liked tile opens its list: the one Lumen keeps, or an import's.
  function openLiked(item: LikedItem) {
    kind = 'liked';
    source = item.from;
    special = null;
  }

  /** The services "Update all" asks, and whose progress the page shows. */
  const updateServices = $derived<ComponentProps<typeof LibraryUpdates>['services']>([
    {
      source: 'youtube',
      status: youtubeImport.status,
      ready: account === 'connected',
      update: () => void youtubeImport.update(),
      cancel: () => void youtubeImport.cancel(),
    },
    {
      source: 'soundcloud',
      status: soundcloudImport.status,
      ready: soundcloud?.account === 'connected',
      update: () => void soundcloudImport.update(),
      cancel: () => void soundcloudImport.cancel(),
    },
    {
      source: 'spotify',
      status: spotify.status,
      ready: true,
      update: () => void spotify.update(),
      cancel: () => void spotify.cancel(),
    },
  ]);

  const dismissals = useDismissals();
  const libraryProblem = $derived(summary?.problem ?? null);
  const problemClosed = $derived(
    libraryProblem !== null && dismissals.has('library:problem', libraryProblem),
  );
  const dismissProblem = () => {
    if (libraryProblem !== null) dismissals.close('library:problem', libraryProblem);
  };
</script>

<div class="page library">
  <div class="library-head">
    <h1 class="library-title">Library</h1>
    <LibraryUpdates part="action" progress={source === null} services={updateServices} />
  </div>
  <LibraryUpdates part="status" progress={source === null} services={updateServices} />

  {#if libraryProblem && !problemClosed}
    <div class="alert mt-8" {@attach escapeCloses(dismissProblem)}>
      <div class="alert-message" role="alert">
        <WarningCircleIcon size={20} weight="fill" aria-hidden="true" />
        <p>
          Lumen could not open its library, so likes and history are off. It left the file as it was.
          Details: {libraryProblem}
        </p>
      </div>
      <IconButton label="Dismiss the library notice" size="sm" onclick={dismissProblem}>
        <XIcon size={16} aria-hidden="true" />
      </IconButton>
    </div>
  {/if}

  <LibraryToolbar
    {kind}
    {source}
    {sort}
    {view}
    onpickkind={pickKind}
    onpicksource={pickSource}
    onsort={(next) => (sort = next)}
    ontoggleview={() => (view = view === 'grid' ? 'list' : 'grid')}
  />

  {#if kind === 'stats'}
    <ListeningStatsView {library} {onartist} />
  {:else if special === 'recent' && summary?.playedCount}
    <section class="library-recent mt-6" aria-labelledby="library-recent">
      <h2 id="library-recent" class="shelf-title mb-2">
        Recently played <span class="text-ink-faint text-[15px] font-normal">
          {countLabel(summary.playedCount, 'song', 'songs')}
        </span>
      </h2>
      <TrackTable
        tracks={recent}
        labelledby="library-recent"
        onplay={(position, source) => {
          const row = recent.row(position);
          if (row) void library.play({ kind: 'recent' }, position, row.id, source);
        }}
        liked={(id) => library.isLiked(id)}
        onlike={(id) => void library.toggle(id)}
        {onqueue}
        onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
      />
    </section>
  {:else if special === 'recent'}
    <EmptyState Icon={ClockCounterClockwiseIcon} title="Nothing played yet">
      Songs you play show up here, the latest first.
    </EmptyState>
  {:else if special === 'review'}
    <ReviewMatches {spotify} />
  {:else}
    {#if source === 'youtube'}
      <ServiceImport
        service="youtube"
        imports={youtubeImport}
        {library}
        {playlists}
        {account}
        showSongs={kind === 'liked'}
        {onqueue}
        {onsettings}
      />
    {:else if source === 'soundcloud'}
      <ServiceImport
        service="soundcloud"
        imports={soundcloudImport}
        {library}
        {playlists}
        account={soundcloud?.account ?? null}
        showSongs={kind === 'liked'}
        {onqueue}
        {onsettings}
      />
    {:else if source === 'spotify'}
      <SpotifyImport
        {spotify}
        {library}
        {playlists}
        {onqueue}
        showSongs={kind === 'liked'}
        onreview={openReview}
        onplay={(position, id, source) =>
          void library.play({ kind: 'spotify' }, position, id, source)}
      />
    {/if}

    <div class="library-sections" class:mt-6={source !== null}>
      <LibraryGrid
        {kind}
        {view}
        {shownLiked}
        {shownPlaylists}
        {shownArtists}
        onopenliked={openLiked}
        onopenplaylist={onopen}
        {onartist}
      />

      {#if likedListed && summary}
        <section aria-labelledby="library-liked">
          <div class="mb-2 flex flex-wrap items-center gap-3">
            <h2 id="library-liked" class="shelf-title">
              Liked songs <span class="text-ink-faint text-[15px] font-normal">
                {countLabel(summary.likedCount, 'song', 'songs')}
              </span>
            </h2>
            <FilterBox
              filter={likedFilter}
              count={summary.likedCount}
              label="Search in liked songs"
              name="liked-search"
            />
          </div>
          {#if likedFilter.found && likedFilter.found.tracks.total === 0}
            <NothingMatches text={likedFilter.found.text} />
          {:else}
            <TrackTable
              tracks={likedFilter.found?.tracks ?? liked}
              filtered={likedFilter.found !== null}
              labelledby="library-liked"
              onplay={(position, source, row) =>
                void library.play({ kind: 'liked' }, position, row.id, source)}
              liked={(id) => library.isLiked(id)}
              onlike={(id) => void library.toggle(id)}
              {onqueue}
              onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
            />
          {/if}
        </section>
      {/if}
    </div>

    {#if kind === 'liked' && source === null && !summary?.likedCount && !shownLiked.length}
      <EmptyState Icon={HeartIcon} title="No liked songs yet">
        Press the heart on a song, in the results or the player bar, to keep it here.
      </EmptyState>
    {/if}

    {#if emptyMessage}
      <EmptyState Icon={BooksIcon} title={emptyMessage}>
        {#if kind === 'all'}
          Make a playlist from the sidebar, or press the heart on a song to keep it.
        {:else}
          Add playlists or like songs to fill this tab.
        {/if}
      </EmptyState>
    {/if}
  {/if}
</div>

<style>
  /* The page title at the same scale as Home and Discover, not the hero's size. */
  .library-title {
    font-family: var(--font-display);
    font-size: 2rem;
    font-weight: 700;
    letter-spacing: -0.03em;
    line-height: 1.1;
  }

  .library-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .library-sections {
    display: grid;
    gap: 24px;
  }
</style>
