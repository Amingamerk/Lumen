<script lang="ts">
  import BooksIcon from 'phosphor-svelte/lib/BooksIcon';
  import HeartIcon from 'phosphor-svelte/lib/HeartIcon';
  import WarningCircleIcon from 'phosphor-svelte/lib/WarningCircleIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import ClockCounterClockwiseIcon from 'phosphor-svelte/lib/ClockCounterClockwiseIcon';
  import ReviewMatches from '../lib/components/ReviewMatches.svelte';
  import VirtualPlaylistGrid from '../lib/components/VirtualPlaylistGrid.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import SoundcloudImport from '../lib/components/SoundcloudImport.svelte';
  import SpotifyImport from '../lib/components/SpotifyImport.svelte';
  import TrackTable from '../lib/components/TrackTable.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import { escapeCloses, useDismissals } from '../lib/dismissed.svelte';
  import { countLabel } from '../lib/format';
  import type { LibraryPart, LibraryStore } from '../lib/stores/library.svelte';
  import type { QueuePlacement } from '../lib/ipc';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import type { SoundcloudImportStore } from '../lib/stores/soundcloudImport.svelte';
  import type { SpotifyStore } from '../lib/stores/spotify.svelte';
  import { successiveWindows } from '../lib/stores/trackWindow.svelte';

  interface Props {
    playlists: PlaylistsStore;
    library: LibraryStore;
    spotify: SpotifyStore;
    soundcloudImport: SoundcloudImportStore;
    onopen: (id: string) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens Settings, where the accounts are. */
    onsettings: () => void;
  }

  let { playlists, library, spotify, soundcloudImport, onopen, onqueue, onsettings }: Props = $props();

  const parts: { value: LibraryPart; label: string }[] = [
    { value: 'collections', label: 'Playlists' },
    { value: 'liked', label: 'Liked songs' },
    { value: 'recent', label: 'Recently played' },
    { value: 'spotify', label: 'Imported from Spotify' },
    { value: 'soundcloud', label: 'Imported from SoundCloud' },
    { value: 'review', label: 'Review matches' },
  ];

  const summary = $derived(library.summary);

  const dismissals = useDismissals();
  const libraryProblem = $derived(summary?.problem ?? null);
  const problemClosed = $derived(
    libraryProblem !== null && dismissals.has('library:problem', libraryProblem),
  );
  const dismissProblem = () => {
    if (libraryProblem !== null) dismissals.close('library:problem', libraryProblem);
  };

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
</script>

<div class="page">
  <h1 class="page-title">Library</h1>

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

  <fieldset class="mt-8 flex flex-wrap gap-2">
    <legend class="sr-only">Show</legend>
    {#each parts as { value, label } (value)}
      <label class="chip filter-chip">
        <input
          class="sr-only"
          type="radio"
          name="library-part"
          {value}
          checked={library.part === value}
          onchange={() => (library.part = value)}
        />
        <span>{label}</span>
      </label>
    {/each}
  </fieldset>

  {#if library.part === 'spotify'}
    <SpotifyImport
      {spotify}
      onplay={(position, id, source) =>
        void library.play({ kind: 'spotify' }, position, id, source)}
    />
  {:else if library.part === 'soundcloud'}
    <SoundcloudImport imports={soundcloudImport} {library} {playlists} {onqueue} {onsettings} />
  {:else if library.part === 'review'}
    <ReviewMatches {spotify} />
  {:else if library.part === 'liked'}
    {#if summary?.likedCount}
      <section class="mt-6" aria-labelledby="library-liked">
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
    {:else}
      <EmptyState Icon={HeartIcon} title="No liked songs yet">
        Press the heart on a song, in the results or the player bar, to keep it here.
      </EmptyState>
    {/if}
  {:else if library.part === 'recent'}
    {#if summary?.playedCount}
      <section class="mt-6" aria-labelledby="library-recent">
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
    {:else}
      <EmptyState Icon={ClockCounterClockwiseIcon} title="Nothing played yet">
        Songs you play show up here, the latest first.
      </EmptyState>
    {/if}
  {:else if playlists.playlists?.length === 0}
    <EmptyState Icon={BooksIcon} title="Your library is empty">
      Make a playlist from the sidebar, or press the heart on a song to keep it.
    </EmptyState>
  {:else if playlists.playlists}
    <section class="mt-9" aria-labelledby="library-playlists">
      <h2 id="library-playlists" class="shelf-title mb-2">Playlists</h2>
      <VirtualPlaylistGrid
        playlists={playlists.playlists}
        labelledby="library-playlists"
        {onopen}
      />
    </section>
  {/if}
</div>
