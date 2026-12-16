<!--
  The library page: a grid (or list) of the whole library — the liked lists up
  front as tinted tiles, then the playlists, then the artists — with the
  YouTube Music, SoundCloud and Spotify imports behind their source chips, and
  the songs themselves a tap away from a tile or a chip.
-->
<script lang="ts">
  import ArrowsDownUpIcon from 'phosphor-svelte/lib/ArrowsDownUpIcon';
  import CheckIcon from 'phosphor-svelte/lib/CheckIcon';
  import BooksIcon from 'phosphor-svelte/lib/BooksIcon';
  import HeartIcon from 'phosphor-svelte/lib/HeartIcon';
  import TableIcon from 'phosphor-svelte/lib/TableIcon';
  import ClockCounterClockwiseIcon from 'phosphor-svelte/lib/ClockCounterClockwiseIcon';
  import ListIcon from 'phosphor-svelte/lib/ListIcon';
  import WarningCircleIcon from 'phosphor-svelte/lib/WarningCircleIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { untrack } from 'svelte';
  import LibraryUpdates from '../lib/components/LibraryUpdates.svelte';
  import ReviewMatches from '../lib/components/ReviewMatches.svelte';
  import SoundcloudImport from '../lib/components/SoundcloudImport.svelte';
  import SpotifyImport from '../lib/components/SpotifyImport.svelte';
  import YoutubeImport from '../lib/components/YoutubeImport.svelte';
  import TrackTable from '../lib/components/TrackTable.svelte';
  import CoverArt from '../lib/components/CoverArt.svelte';
  import ItemGrid from '../lib/components/ItemGrid.svelte';
  import VirtualRows from '../lib/components/VirtualRows.svelte';
  import SourceBadge from '../lib/components/SourceBadge.svelte';
  import Card from '../lib/components/ui/Card.svelte';
  import Chip from '../lib/components/ui/Chip.svelte';
  import ContextMenu from '../lib/components/ui/ContextMenu.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import Tooltip from '../lib/components/ui/Tooltip.svelte';
  import { MenuState } from '../lib/components/ui/menu.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import { escapeCloses, useDismissals } from '../lib/dismissed.svelte';
  import { countLabel } from '../lib/format';
  import type {
    AccountStatus,
    LibraryArtist,
    QueuePlacement,
    SoundcloudStatus,
    SourceKind,
  } from '../lib/ipc';
  import { SOURCE_BADGES, SOURCE_NAMES } from '../lib/sources';
  import {
    artistItems,
    itemLabel,
    itemLine,
    likedItems,
    playlistItems,
    sortItems,
    type ArtistItem,
    type LibraryItem,
    type LibrarySort,
    type LikedItem,
    type PlaylistItem,
  } from '../lib/libraryItems';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import type { SoundcloudImportStore } from '../lib/stores/soundcloudImport.svelte';
  import type { SpotifyStore } from '../lib/stores/spotify.svelte';
  import type { YoutubeImportStore } from '../lib/stores/youtubeImport.svelte';
  import type { LibraryPart, LibraryStore } from '../lib/stores/library.svelte';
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

  /** Which tiles the page browses: everything, or one kind at a time. */
  type Kind = 'all' | 'playlists' | 'artists' | 'liked';
  type ViewMode = 'grid' | 'list';
  /** A tab of songs Rust's other pages sent us to. */
  type Special = 'recent' | 'review' | null;

  // The Library tab chosen elsewhere, mapped onto the chips. Typing in the
  // chips moves the page itself, so only outside updates land here.
  const PART_STARTS: Record<LibraryPart, { kind: Kind; source: SourceKind | null; special: Special }> = {
    collections: { kind: 'all', source: null, special: null },
    liked: { kind: 'liked', source: null, special: null },
    recent: { kind: 'all', source: null, special: 'recent' },
    review: { kind: 'all', source: null, special: 'review' },
    spotify: { kind: 'liked', source: 'spotify', special: null },
    soundcloud: { kind: 'liked', source: 'soundcloud', special: null },
    youtube: { kind: 'liked', source: 'youtube', special: null },
  };

  let kind = $state<Kind>('all');
  let source = $state<SourceKind | null>(null);
  let special = $state<Special>(null);

  /** The tab Rust's other pages land us on is the page, before the first paint. */
  $effect.pre(() => applyPart(library.part));
  /** It can land while the page is up, from the sidebar's entries too. */
  $effect(() => applyPart(library.part));

  /** Shows the tab `part` Rust landed on, and takes it, so it is not repeated. */
  function applyPart(part: LibraryPart) {
    if (part === 'collections') return;
    const moved = PART_STARTS[part];
    kind = moved.kind;
    source = moved.source;
    special = moved.special;
    void library.go('collections');
  }

  // What the chips choose: one kind, maybe one source, an order, a layout.
  const KINDS: { value: Kind; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'playlists', label: 'Playlists' },
    { value: 'artists', label: 'Artists' },
    { value: 'liked', label: 'Liked songs' },
  ];
  const SORTS = [
    { label: 'Recent', value: 'newest' },
    { label: 'Alphabetical', value: 'name' },
    { label: 'Most songs', value: 'songs' },
  ] as const;
  const SORT_LABEL: Record<LibrarySort, string> = {
    added: 'Date added',
    newest: 'Recent',
    name: 'Alphabetical',
    songs: 'Most songs',
  };
  let sort = $state<LibrarySort>('newest');
  let view = $state<ViewMode>('grid');
  const sortMenu = new MenuState();

  function pickKind(next: Kind) {
    kind = next;
    special = null;
  }

  function pickSource(next: SourceKind | null) {
    source = next;
    special = null;
  }

  function openReview() {
    special = 'review';
  }

  function showSorts(event: MouseEvent) {
    sortMenu.show(
      event,
      'Sort your library',
      SORTS.map(({ label, value }) => ({
        label,
        Icon: value === sort ? CheckIcon : ArrowsDownUpIcon,
        onselect: () => (sort = value),
      })),
    );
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

  /** What to say of an empty browse, while there is nothing to say yet too. */
  const emptyMessage = $derived.by<string | null>(() => {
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

  const dismissals = useDismissals();
  const libraryProblem = $derived(summary?.problem ?? null);
  const problemClosed = $derived(
    libraryProblem !== null && dismissals.has('library:problem', libraryProblem),
  );
  const dismissProblem = () => {
    if (libraryProblem !== null) dismissals.close('library:problem', libraryProblem);
  };
</script>

{#snippet likedTile(item: LikedItem)}
  <Card title={item.name} label={itemLabel(item)} onplay={() => openLiked(item)}>
    {#snippet cover()}
      <span class="liked-cover" data-source={item.from ?? undefined}>
        <HeartIcon size={18} weight="fill" aria-hidden="true" />
      </span>
    {/snippet}
    {#snippet subtitle()}
      <span class="min-w-0 truncate">{countLabel(item.count, 'song', 'songs')}</span>
      {#if item.from}
        <SourceBadge source={item.from} badge={SOURCE_BADGES[item.from]} />
      {/if}
    {/snippet}
  </Card>
{/snippet}

{#snippet playlistTile(item: PlaylistItem)}
  <Card
    title={item.name}
    label={`${item.name}, playlist${item.from ? ` from ${SOURCE_NAMES[item.from]}` : ''}, ${countLabel(item.count, 'track', 'tracks')}`}
    href="#playlist/{item.id}"
    onopen={() => onopen(item.id)}
  >
    {#snippet cover()}
      <CoverArt title={item.name} trackId={item.cover} size={300} />
    {/snippet}
    {#snippet subtitle()}
      <span class="min-w-0 truncate">{countLabel(item.count, 'track', 'tracks')}</span>
      {#if item.from}
        <SourceBadge source={item.from} badge={SOURCE_BADGES[item.from]} />
      {/if}
    {/snippet}
  </Card>
{/snippet}

{#snippet artistTile(item: ArtistItem)}
  <Card
    title={item.name}
    label={`Search YouTube Music for ${item.name}, artist`}
    round
    onplay={() => onartist(item.name)}
  >
    {#snippet cover()}
      <CoverArt title={item.name} trackId={item.cover} size={300} />
    {/snippet}
    {#snippet subtitle()}
      <span class="min-w-0 truncate">{countLabel(item.count, 'song', 'songs')}</span>
    {/snippet}
  </Card>
{/snippet}

{#snippet rowFace(item: LibraryItem)}
  {#if item.kind === 'liked'}
    <span class="library-cover">
      <span class="liked-cover" data-source={item.from ?? undefined}>
        <HeartIcon size={18} weight="fill" aria-hidden="true" />
      </span>
    </span>
  {:else}
    <span class="library-cover" data-round={item.kind === 'artists' ? '' : undefined}>
      <CoverArt title={item.name} trackId={item.cover} />
    </span>
  {/if}
  <span class="flex min-w-0 flex-col">
    <span class="text-ink truncate font-semibold">{item.name}</span>
    <span class="text-ink-faint truncate text-[13px]">{itemLine(item)}</span>
  </span>
{/snippet}

<div class="page library">
  <h1 class="page-title">Library</h1>

  <LibraryUpdates
    progress={source === null}
    services={[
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
    ]}
  />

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

  <div class="library-toolbar">
    <div class="library-chip-row">
      <fieldset class="library-chips" aria-label="Show your library">
        {#each KINDS as { value, label } (value)}
          <Chip name="library-part" {value} selected={kind === value} onselect={() => pickKind(value)}>
            {label}
          </Chip>
        {/each}
      </fieldset>
      <fieldset class="library-chips library-source-set" aria-label="Filter by source">
        {#each (Object.keys(SOURCE_NAMES) as SourceKind[]) as sourceKind (sourceKind)}
          <Chip
            selected={source === sourceKind}
            onselect={() => pickSource(source === sourceKind ? null : sourceKind)}
          >
            {SOURCE_NAMES[sourceKind]}
          </Chip>
        {/each}
      </fieldset>
    </div>
    <div class="library-tools-page">
      <button type="button" class="library-sort" aria-haspopup="menu" onclick={showSorts}>
        <span class="sr-only">Sort:</span>
        {SORT_LABEL[sort]}
        <ArrowsDownUpIcon size={14} aria-hidden="true" />
      </button>
      <Tooltip label={view === 'grid' ? 'Show as a list' : 'Show as a grid'}>
        <IconButton
          label={view === 'grid' ? 'Show the library as a list' : 'Show the library as a grid'}
          size="sm"
          aria-pressed={view === 'list' || undefined}
          onclick={() => (view = view === 'grid' ? 'list' : 'grid')}
        >
          {#if view === 'grid'}
            <ListIcon size={20} aria-hidden="true" />
          {:else}
            <TableIcon size={20} aria-hidden="true" />
          {/if}
        </IconButton>
      </Tooltip>
    </div>
  </div>

  {#if special === 'recent' && summary?.playedCount}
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
      <YoutubeImport
        imports={youtubeImport}
        {library}
        {playlists}
        {account}
        showSongs={kind === 'liked'}
        {onqueue}
        {onsettings}
      />
    {:else if source === 'soundcloud'}
      <SoundcloudImport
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
      {#if shownLiked.length}
        <section class="library-section" aria-labelledby="library-liked-songs">
          <h2 id="library-liked-songs" class="shelf-title mb-2">
            {kind === 'liked' ? 'Imported liked songs' : 'Liked songs'}
          </h2>
          {#if view === 'grid'}
            <ItemGrid
              items={shownLiked}
              labelledby="library-liked-songs"
              key={(item) => item.key}
              rowClass="library-card-item"
            >
              {#snippet row(item: LikedItem)}
                {@render likedTile(item)}
              {/snippet}
            </ItemGrid>
          {:else}
            <VirtualRows
              items={shownLiked}
              rowHeight={64}
              labelledby="library-liked-songs"
              key={(item) => item.key}
              rowClass="library-row"
            >
              {#snippet row(item: LikedItem)}
                <button
                  type="button"
                  class="nav-link library-item"
                  aria-label={itemLabel(item)}
                  onclick={() => openLiked(item)}
                >
                  {@render rowFace(item)}
                </button>
              {/snippet}
            </VirtualRows>
          {/if}
        </section>
      {/if}

      {#if (kind === 'all' || kind === 'playlists') && shownPlaylists.length}
        <section class="library-section" aria-labelledby="library-playlists">
          <h2 id="library-playlists" class="shelf-title mb-2">Playlists</h2>
          {#if view === 'grid'}
            <ItemGrid
              items={shownPlaylists}
              labelledby="library-playlists"
              key={(item) => item.key}
              rowClass="library-card-item"
            >
              {#snippet row(item: PlaylistItem)}
                {@render playlistTile(item)}
              {/snippet}
            </ItemGrid>
          {:else}
            <VirtualRows
              items={shownPlaylists}
              rowHeight={64}
              labelledby="library-playlists"
              key={(item) => item.key}
              rowClass="library-row"
            >
              {#snippet row(item: PlaylistItem)}
                <a
                  class="nav-link library-item"
                  href="#playlist/{item.id}"
                  draggable="false"
                  aria-label={itemLabel(item)}
                  onclick={(event) => {
                    event.preventDefault();
                    onopen(item.id);
                  }}
                >
                  {@render rowFace(item)}
                </a>
              {/snippet}
            </VirtualRows>
          {/if}
        </section>
      {/if}

      {#if (kind === 'all' || kind === 'artists') && shownArtists.length}
        <section class="library-section" aria-labelledby="library-artists">
          <h2 id="library-artists" class="shelf-title mb-2">Artists</h2>
          {#if view === 'grid'}
            <ItemGrid
              items={shownArtists}
              labelledby="library-artists"
              key={(item) => item.key}
              rowClass="library-card-item"
            >
              {#snippet row(item: ArtistItem)}
                {@render artistTile(item)}
              {/snippet}
            </ItemGrid>
          {:else}
            <VirtualRows
              items={shownArtists}
              rowHeight={64}
              labelledby="library-artists"
              key={(item) => item.key}
              rowClass="library-row"
            >
              {#snippet row(item: ArtistItem)}
                <button
                  type="button"
                  class="nav-link library-item"
                  aria-label={`Search YouTube Music for ${item.name}, artist`}
                  onclick={() => onartist(item.name)}
                >
                  {@render rowFace(item)}
                </button>
              {/snippet}
            </VirtualRows>
          {/if}
        </section>
      {/if}

      {#if kind === 'liked' && source === null && summary?.likedCount}
        <section aria-labelledby="library-liked">
          <h2 id="library-liked" class="shelf-title mb-2">
            Liked songs <span class="text-ink-faint text-[15px] font-normal">
              {countLabel(summary.likedCount, 'song', 'songs')}
            </span>
          </h2>
          <TrackTable
            tracks={liked}
            labelledby="library-liked"
            onplay={(position, source) => {
              const row = liked.row(position);
              if (row) void library.play({ kind: 'liked' }, position, row.id, source);
            }}
            liked={(id) => library.isLiked(id)}
            onlike={(id) => void library.toggle(id)}
            {onqueue}
            onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
          />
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
          They are worth keeping, so you can find them again here.
        {/if}
      </EmptyState>
    {/if}
  {/if}
</div>

{#if sortMenu.open}
  <ContextMenu {...sortMenu.open} onclose={() => sortMenu.close()} />
{/if}

<style>
  .library-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px 16px;
    margin: 4px 0 16px;
  }

  .library-chip-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .library-source-set {
    margin-left: 8px;
  }

  .library-tools-page {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  .library-sections {
    display: grid;
    gap: 24px;
  }

  .library-section {
    /* The grids bleed 8px either side; the headings do not. */
    margin-inline: -8px;
    padding-inline: 8px;
  }
</style>
