<!-- The results of a search: top result, songs, then shelves of albums, artists and playlists. -->
<script lang="ts">
  import CoverArt from './CoverArt.svelte';
  import HitList from './HitList.svelte';
  import TrackList from './TrackList.svelte';
  import { releasePointerFocus } from '../focus';
  import { hitLabel } from '../format';
  import type { HitRow, QueuePlacement, SearchView } from '../ipc';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';

  interface Props {
    /** A search that found things. */
    found: SearchView;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** Plays the chosen result. */
    onplay: (trackId: string) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens the page of an album, artist or playlist. */
    onopen: (hit: HitRow) => void;
  }

  let { found, library, playlists, onplay, onqueue, onopen }: Props = $props();

  const topLine = $derived(
    found.top ? [...found.top.best.by, found.top.best.detail].filter(Boolean).join(' · ') : '',
  );
</script>

<div class="mt-8 flex flex-col gap-9">
  {#if found.top}
    {@const top = found.top}
    <section aria-labelledby="search-top">
      <h2 id="search-top" class="shelf-title mb-3">Top result</h2>
      <div class="@container">
        <div class="grid gap-6 @3xl:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
          <div class="bg-raise/40 relative flex items-center gap-5 rounded-panel p-5">
            <div class="size-24 shrink-0 {top.best.kind === 'artist' ? '[&_.art]:rounded-full' : ''}">
              <CoverArt title={top.best.title} trackId={top.best.hasArt ? top.best.id : null} />
            </div>
            <div class="min-w-0">
              <h3 class="font-display truncate text-2xl font-semibold" title={top.best.title}>
                {top.best.title}
              </h3>
              <p class="text-ink-faint mt-1 truncate text-[13px]">
                <span class="text-ink-soft font-semibold">{hitLabel(top.best.kind)}</span>
                {#if topLine}<span aria-hidden="true"> · </span>{topLine}{/if}
              </p>
            </div>
            {#if top.best.openable}
              <!-- Lies over the whole card. -->
              <button
                type="button"
                class="row-play !rounded-panel"
                aria-label="Open {top.best.title}"
                onclick={(event) => {
                  releasePointerFocus(event);
                  onopen(top.best);
                }}
              ></button>
            {/if}
          </div>
          {#if top.songs.length}
            <TrackList tracks={top.songs} labelledby="search-top" {onplay} compact />
          {/if}
        </div>
      </div>
    </section>
  {/if}
  {#if found.tracks.length}
    <section aria-labelledby="search-tracks">
      <h2 id="search-tracks" class="shelf-title mb-3">Songs</h2>
      <TrackList
        tracks={found.tracks}
        labelledby="search-tracks"
        {onplay}
        {onqueue}
        liked={(id) => library.isLiked(id)}
        onlike={(id) => void library.toggle(id)}
        onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
      />
    </section>
  {/if}
  {#each [{ id: 'search-albums', title: 'Albums', hits: found.albums }, { id: 'search-artists', title: 'Artists', hits: found.artists }, { id: 'search-playlists', title: 'Playlists', hits: found.playlists }] as shelf (shelf.id)}
    {#if shelf.hits.length}
      <section aria-labelledby={shelf.id}>
        <h2 id={shelf.id} class="shelf-title mb-3">{shelf.title}</h2>
        <HitList hits={shelf.hits} labelledby={shelf.id} {onopen} />
      </section>
    {/if}
  {/each}
</div>
