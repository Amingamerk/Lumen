<!-- The results of a search: top result, songs, then horizontal shelves of artists, albums and playlists. -->
<script lang="ts">
  import CoverArt from './CoverArt.svelte';
  import TrackList from './TrackList.svelte';
  import Shelf from './ui/Shelf.svelte';
  import Card from './ui/Card.svelte';
  import ContextMenu from './ui/ContextMenu.svelte';
  import { MenuState } from './ui/menu.svelte';
  import { releasePointerFocus } from '../focus';
  import { hitLabel, hitLine } from '../format';
  import type { HitRow, QueuePlacement, SearchView, SourceKind, TrackRow } from '../ipc';
  import { usePlayback } from '../playback';
  import { useRadio } from '../radio';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';
  import { buildTrackMenuItems } from '../trackMenu';

  interface Props {
    /** A search that found things. */
    found: SearchView;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** Plays the chosen result, from the source picked if one was. */
    onplay: (trackId: string, source?: SourceKind) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens the page of an album, artist or playlist. */
    onopen: (hit: HitRow) => void;
  }

  let { found, library, playlists, onplay, onqueue, onopen }: Props = $props();

  const topLine = $derived(
    found.top ? [...found.top.best.by, found.top.best.detail].filter(Boolean).join(' · ') : '',
  );

  /** As many quick-play rows as Rust puts on a card (`QUICK_SONGS`). */
  const QUICK_SONGS = 3;

  // A top result that is a song is played from its card, so no list repeats it.
  const topId = $derived(found.top?.best.kind === 'song' ? found.top.best.id : null);
  const topSong = $derived(
    [...found.tracks, ...(found.top?.songs ?? [])].find((track) => track.id === topId),
  );
  const songs = $derived(found.tracks.filter((track) => track.id !== topId));
  /** The card's songs. In place of a top song, the next best of the list move up. */
  const quick = $derived.by(() => {
    const card = found.top?.songs ?? [];
    if (topId === null) return card;
    const others = card.filter((track) => track.id !== topId);
    const next = songs.filter((track) => !others.some((other) => other.id === track.id));
    return [...others, ...next].slice(0, QUICK_SONGS);
  });

  /** What a row of either song list offers, beside playing and queueing. */
  const rowActions = {
    liked: (id: string) => library.isLiked(id),
    onlike: (id: string) => void library.toggle(id),
    onadd: (row: TrackRow) => playlists.choose({ trackId: row.id, title: row.title }),
  };

  const radio = useRadio();
  const connected = usePlayback();
  const cardMenu = new MenuState();

  /** The card of a top song has no buttons of a row, so its menu holds them. */
  function songMenu(track: TrackRow) {
    return cardMenu.handler(track.title, () =>
      buildTrackMenuItems({
        track,
        connected: connected(),
        onplay: (source) => onplay(track.id, source),
        radio,
        onqueue: (placement) => onqueue(track.id, placement, track.title),
        onadd: () => rowActions.onadd(track),
        isLiked: rowActions.liked(track.id),
        onlike: () => rowActions.onlike(track.id),
      }),
    );
  }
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
        <!-- Beside the card only from 54rem, where a quick-play row still has room for its title. -->
        <div class="grid gap-6 @min-[54rem]:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
          <div
            class="bg-raise/40 relative flex items-center gap-5 rounded-card p-5"
            {...topSong ? songMenu(topSong) : {}}
          >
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
            <!-- Either button lies over the whole card. -->
            {#if topId !== null}
              <button
                type="button"
                class="row-play !rounded-card"
                aria-label="Play {top.best.title} by {top.best.by.join(', ')}"
                onclick={(event) => {
                  releasePointerFocus(event);
                  onplay(top.best.id);
                }}
              ></button>
            {:else if top.best.openable}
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
          {#if quick.length}
            <TrackList tracks={quick} labelledby="search-top" {onplay} {onqueue} {...rowActions} />
          {/if}
        </div>
      </div>
    </section>
  {/if}
  {#if songs.length}
    <section aria-labelledby="search-tracks">
      <h2 id="search-tracks" class="shelf-title mb-3">Songs</h2>
      <TrackList
        tracks={songs}
        labelledby="search-tracks"
        {onplay}
        {onqueue}
        {...rowActions}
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
{#if cardMenu.open}
  <ContextMenu {...cardMenu.open} onclose={() => cardMenu.close()} />
{/if}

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
