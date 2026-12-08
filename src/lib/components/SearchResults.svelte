<!-- The results of a search: top result, songs, then horizontal shelves of artists, albums and playlists. -->
<script lang="ts">
  import CoverArt from './CoverArt.svelte';
  import TrackList from './TrackList.svelte';
  import Shelf from './ui/Shelf.svelte';
  import Card from './ui/Card.svelte';
  import { releasePointerFocus } from '../focus';
  import { hitLabel, hitLine } from '../format';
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

{#snippet hitCard(hit: HitRow, round = false)}
  <li class="min-w-0">
    <Card
      title={hit.title}
      label={hit.openable ? `Open ${hit.title}` : undefined}
      {round}
      href={hit.openable ? `#hit/${hit.id}` : undefined}
      onopen={hit.openable ? () => onopen(hit) : undefined}
    >
      {#snippet cover()}
        <CoverArt title={hit.title} trackId={hit.hasArt ? hit.id : null} size={300} />
      {/snippet}
      {#snippet subtitle()}
        <span class="min-w-0 truncate">{hitLine(hit)}</span>
      {/snippet}
    </Card>
  </li>
{/snippet}

<div class="mt-8 flex flex-col gap-9">
  {#if found.top}
    {@const top = found.top}
    <section aria-labelledby="search-top">
      <h2 id="search-top" class="shelf-title mb-3">Top result</h2>
      <div class="@container">
        <div class="grid gap-6 @3xl:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
          <div class="bg-raise/40 relative flex items-center gap-5 rounded-card p-5">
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
                class="row-play !rounded-card"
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
  {#if found.artists.length}
    <Shelf title="Artists">
      {#each found.artists as hit (hit.id)}
        {@render hitCard(hit, true)}
      {/each}
    </Shelf>
  {/if}
  {#if found.albums.length}
    <Shelf title="Albums">
      {#each found.albums as hit (hit.id)}
        {@render hitCard(hit)}
      {/each}
    </Shelf>
  {/if}
  {#if found.playlists.length}
    <Shelf title="Playlists">
      {#each found.playlists as hit (hit.id)}
        {@render hitCard(hit)}
      {/each}
    </Shelf>
  {/if}
</div>

<style>
  @media (prefers-reduced-motion: reduce) {
    *, ::before, ::after {
      animation-duration: 0.01ms !important;
      animation-iteration-count: 1 !important;
      transition-duration: 0.01ms !important;
      scroll-behavior: auto !important;
    }
  }
</style>
