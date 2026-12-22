<script lang="ts">
  import BroadcastIcon from '../lib/icons/BroadcastIcon.svelte';
  import CompassIcon from '../lib/icons/CompassIcon.svelte';
  import { onMount } from 'svelte';
  import { releasePointerFocus } from '../lib/focus';
  import CoverArt from '../lib/components/CoverArt.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import PlaylistCard from '../lib/components/PlaylistCard.svelte';
  import TrackCard from '../lib/components/TrackCard.svelte';
  import ContextMenu from '../lib/components/ui/ContextMenu.svelte';
  import { MenuState } from '../lib/components/ui/menu.svelte';
  import Chip from '../lib/components/ui/Chip.svelte';
  import Shelf from '../lib/components/ui/Shelf.svelte';
  import type { QueuePlacement, SourceFilter, SourceKind, TrackRow } from '../lib/ipc';
  import { usePlayback } from '../lib/playback';
  import { useRadio } from '../lib/radio';
  import { SOURCE_NAMES } from '../lib/sources';
  import { buildTrackMenuItems } from '../lib/trackMenu';
  import type { CatalogStore } from '../lib/stores/catalog.svelte';
  import type { LibraryStore } from '../lib/stores/library.svelte';

  interface Props {
    catalog: CatalogStore;
    library: LibraryStore;
    onopen: (id: string) => void;
    onqueue?: (trackId: string, placement: QueuePlacement, title: string) => void;
  }

  let { catalog, library, onopen, onqueue }: Props = $props();

  onMount(() => void catalog.openDiscover());

  const connected = usePlayback();
  const startRadio = useRadio();
  const seedMenu = new MenuState();
  const CHIPS: { value: SourceFilter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'youtube', label: SOURCE_NAMES.youtube },
    { value: 'soundcloud', label: SOURCE_NAMES.soundcloud },
    { value: 'spotify', label: SOURCE_NAMES.spotify },
  ];

  const found = $derived(catalog.discover);
  /** The source the sections on show are filtered by. */
  const source = $derived(found?.source ?? null);
  const bare = $derived(
    found !== null &&
      !found.recentSeeds.length &&
      !found.because.length &&
      !found.forYou.length &&
      !found.playlists.length &&
      !found.rediscover.length,
  );

  const chipsShown = $derived(found !== null && !(bare && !source));

  /** Queues the row as it is shown and plays from the card pressed. */
  function play(cards: TrackRow[], position: number, chosenSource?: SourceKind) {
    void library.play(
      { kind: 'row', ids: cards.map((card) => card.id) },
      position,
      cards[position].id,
      chosenSource,
    );
  }
</script>

{#snippet trackCards(cards: TrackRow[])}
  {#each cards as track, position (track.id)}
    {@const isConnected = connected()}
    {@const playable = !(track.unmatched === true && !isConnected) && !track.unplayable}
    <li class="min-w-0">
      <TrackCard
        {track}
        onplay={() => play(cards, position)}
        onmenu={() =>
          buildTrackMenuItems({
            track,
            playable,
            connected: isConnected,
            onqueue: onqueue
              ? (placement, title) => onqueue(track.id, placement, title)
              : undefined,
            radio: startRadio,
            isLiked: library.isLiked(track.id),
            onlike: () => void library.toggle(track.id),
            onplay: (chosenSource) => play(cards, position, chosenSource),
          })}
      />
    </li>
  {/each}
{/snippet}

<div class="page home discover-page">
  <!-- Hidden, not left out: the heading does not move when the chips appear. -->
  <fieldset class="home-chips" style:visibility={chipsShown ? null : 'hidden'} disabled={!chipsShown}>
    <legend class="sr-only">Source</legend>
    {#each CHIPS as { value, label } (value)}
      <Chip
        name="discover-source"
        {value}
        selected={catalog.discoverSource === value}
        onselect={() => void catalog.setDiscoverSource(value)}
      >
        {label}
      </Chip>
    {/each}
  </fieldset>

  <h1 class="home-greeting">Discover</h1>

  {#if found}
    {#if bare && !source}
      <EmptyState Icon={CompassIcon} title="Nothing to discover yet">
        Play and like a few songs. Mixes, picks and playlists for you will gather here.
      </EmptyState>
    {:else if bare && source}
      <p class="text-ink-faint">Nothing from {SOURCE_NAMES[source]} here yet.</p>
    {/if}

    {#if found.recentSeeds.length}
      <section class="shelf" aria-labelledby="discover-seeds-title">
        <div class="shelf-head">
          <h2 id="discover-seeds-title" class="shelf-title">Start a mix from what you played</h2>
        </div>
        <ul class="seed-tiles">
          {#each found.recentSeeds as track (track.id)}
            {@const artists = track.artists.join(', ')}
            {@const start = () => startRadio?.(track.id)}
            <li class="min-w-0">
              <button
                type="button"
                class="seed-tile"
                title={track.title}
                aria-label={artists
                  ? `Start a mix from ${track.title}, ${artists}`
                  : `Start a mix from ${track.title}`}
                onclick={(event) => {
                  releasePointerFocus(event);
                  start();
                }}
                {...seedMenu.handler(track.title, [
                  { label: 'Start radio', Icon: BroadcastIcon, onselect: start },
                ])}
              >
                <span class="seed-art">
                  <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} size={300} />
                </span>
                <span class="seed-text">
                  <span class="seed-title">{track.title}</span>
                  <span class="seed-artist">{artists}</span>
                </span>
                <BroadcastIcon size={22} class="seed-icon" aria-hidden="true" />
              </button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#each found.because as row (row.seed + row.tracks[0]?.id)}
      <Shelf title="Because you played {row.seed}" onplayall={() => play(row.tracks, 0)}>
        {@render trackCards(row.tracks)}
      </Shelf>
    {/each}

    {#if found.forYou.length}
      <Shelf title="Picked from your likes" onplayall={() => play(found.forYou, 0)}>
        {@render trackCards(found.forYou)}
      </Shelf>
    {/if}

    {#if found.playlists.length}
      <Shelf title="Playlists for you">
        {#each found.playlists as playlist (playlist.id)}
          <li class="min-w-0">
            <PlaylistCard {playlist} {onopen} />
          </li>
        {/each}
      </Shelf>
    {/if}

    {#if found.rediscover.length}
      <Shelf title="Rediscover">
        {@render trackCards(found.rediscover)}
      </Shelf>
    {/if}
  {/if}
</div>
{#if seedMenu.open}
  <ContextMenu {...seedMenu.open} onclose={() => seedMenu.close()} />
{/if}
