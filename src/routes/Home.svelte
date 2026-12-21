<script lang="ts">
  import VinylRecordIcon from 'phosphor-svelte/lib/VinylRecordIcon';
  import { onMount } from 'svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import PlaylistCard from '../lib/components/PlaylistCard.svelte';
  import QuickPicks from '../lib/components/QuickPicks.svelte';
  import TrackCard from '../lib/components/TrackCard.svelte';
  import Chip from '../lib/components/ui/Chip.svelte';
  import Shelf from '../lib/components/ui/Shelf.svelte';
  import SongShelf, { type ShelfSong } from '../lib/components/ui/SongShelf.svelte';
  import { greeting, UNPLAYABLE } from '../lib/format';
  import type {
    AccountStatus,
    PlayList,
    QueuePlacement,
    SoundcloudStatus,
    SourceFilter,
    SourceKind,
    SpotifyImport,
    SpotifyPlayback,
    TrackRow,
  } from '../lib/ipc';
  import { usePlayback, useSwitchedOff } from '../lib/playback';
  import { SOURCE_NAMES } from '../lib/sources';
  import type { CatalogStore } from '../lib/stores/catalog.svelte';
  import type { LibraryPart, LibraryStore } from '../lib/stores/library.svelte';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';

  interface Props {
    catalog: CatalogStore;
    library: LibraryStore;
    playlists: PlaylistsStore;
    account: AccountStatus | null;
    soundcloud: SoundcloudStatus | null;
    spotify: SpotifyImport | null;
    spotifyPlayback: SpotifyPlayback | null;
    /** The id of the song that is playing. */
    playing?: string | null;
    onsettings: () => void;
    onopen: (id: string) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens the Library on this tab. */
    onshowall: (part: LibraryPart) => void;
  }

  let {
    catalog,
    library,
    playlists,
    account,
    soundcloud,
    spotify,
    spotifyPlayback,
    playing = null,
    onsettings,
    onopen,
    onqueue,
    onshowall,
  }: Props = $props();

  onMount(() => {
    const leave = catalog.watchHome();
    void catalog.loadRecs();
    return leave;
  });

  const connected = usePlayback();
  const switchedOff = useSwitchedOff();
  /** Said once for each visit, so it does not change under the listener. */
  const hello = greeting(new Date());
  const CHIPS: { value: SourceFilter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'youtube', label: SOURCE_NAMES.youtube },
    { value: 'soundcloud', label: SOURCE_NAMES.soundcloud },
    { value: 'spotify', label: SOURCE_NAMES.spotify },
  ];

  const home = $derived(catalog.home);
  const recs = $derived(catalog.recs);
  /** The source the shelves on show are filtered by. */
  const source = $derived(home?.source ?? null);

  /** The recommendation rows are whole, so what the chip leaves of them is all there is. */
  const recommended = $derived.by(() => {
    const only = (cards: TrackRow[]) =>
      source ? cards.filter((card) => card.sources.some((tag) => tag.source === source)) : cards;
    return {
      seed: recs?.because?.seed,
      because: only(recs?.because?.tracks ?? []),
      more: only(recs?.more ?? []),
      rediscover: only(recs?.rediscover ?? []),
    };
  });
  const noRows = $derived(
    !recommended.because.length && !recommended.more.length && !recommended.rediscover.length,
  );

  const bare = $derived(
    home !== null && !home.recent.length && !home.liked.length && !home.playlists.length,
  );
  // Known only once the rows have answered, so the message does not show and then vanish.
  const empty = $derived(bare && recs !== null && noRows);
  const servicesLoaded = $derived(
    account !== null && soundcloud !== null && spotify !== null && spotifyPlayback !== null,
  );
  const spotifyImportConnected = $derived(
    spotify?.signInKept === true ||
      spotify?.state === 'importing' ||
      spotify?.state === 'paused' ||
      spotify?.state === 'coolingDown' ||
      spotify?.state === 'stopped' ||
      spotify?.state === 'expired',
  );
  const serviceConnected = $derived(
    account === 'connected' ||
      soundcloud?.account === 'connected' ||
      spotifyImportConnected ||
      spotifyPlayback?.connected === true,
  );
  const showEmpty = $derived(empty && !source && (servicesLoaded || serviceConnected));
  const chipsShown = $derived(!showEmpty && home !== null);

  /** A song with no match plays only on the Spotify playback account. */
  const waiting = (track: TrackRow) => track.unmatched === true && !connected();

  /**
   * Queues `list` and plays from the card pressed. A row with no list of its
   * own, or one the chip has filtered, is queued as it is shown.
   */
  function play(list: PlayList | null, cards: TrackRow[], position: number, chosenSource?: SourceKind) {
    const whole = list && !source ? list : null;
    void library.play(
      whole ?? { kind: 'row', ids: cards.map((card) => card.id) },
      position,
      cards[position].id,
      chosenSource,
    );
  }

  function playAll(list: PlayList | null, cards: TrackRow[]) {
    const first = cards.findIndex((card) => !card.unplayable && !waiting(card));
    if (first >= 0) play(list, cards, first);
  }

  function songs(cards: TrackRow[]): ShelfSong[] {
    return cards.map((track) => {
      const note = waiting(track)
        ? switchedOff()
          ? 'Spotify playback is off'
          : 'Not matched yet'
        : track.unplayable && UNPLAYABLE[track.unplayable];
      const artists = track.artists.join(', ');
      return {
        id: track.id,
        title: track.title,
        meta: note ? `${note} · ${artists}` : artists,
        hasArt: track.hasArt,
        off: !!note,
        track,
      };
    });
  }
</script>

{#snippet trackCards(list: PlayList | null, cards: TrackRow[])}
  {#each cards as track, position (track.id)}
    <li class="min-w-0">
      <TrackCard {track} onplay={() => play(list, cards, position)} />
    </li>
  {/each}
{/snippet}

<div class="page home">
  <!-- Hidden, not left out: the greeting does not move when the chips appear. -->
  <fieldset class="home-chips" style:visibility={chipsShown ? null : 'hidden'} disabled={!chipsShown}>
    <legend class="sr-only">Source</legend>
    {#each CHIPS as { value, label } (value)}
      <Chip
        name="home-source"
        {value}
        selected={catalog.homeSource === value}
        onselect={() => void catalog.setHomeSource(value)}
      >
        {label}
      </Chip>
    {/each}
  </fieldset>

  <h1 class="home-greeting">{hello}</h1>

  {#if showEmpty}
    {#if !serviceConnected}
      <EmptyState Icon={VinylRecordIcon} title="Welcome to Lumen">
        One library and queue across YouTube Music, SoundCloud and Spotify.
        {#snippet actions()}
          <button type="button" class="btn btn-primary btn-md" onclick={onsettings}>Connect a service</button>
        {/snippet}
      </EmptyState>
    {:else}
      <EmptyState Icon={VinylRecordIcon} title="Nothing to play yet">
        Search for a song and play it. Your recent songs, likes and playlists will gather here.
      </EmptyState>
    {/if}
  {:else if home}
    {#if home.quick.length}
      <QuickPicks
        picks={home.quick}
        {playing}
        {onopen}
        onplay={(track) => {
          const index = home.recent.findIndex(({ id }) => id === track.id);
          if (index < 0) play(null, [track], 0);
          else play({ kind: 'recent' }, home.recent, index);
        }}
      />
    {/if}

    {#if home.recent.length}
      <Shelf
        title="Listen again"
        eyebrow="Recently played"
        allLabel="More"
        onall={() => onshowall('recent')}
      >
        {@render trackCards({ kind: 'recent' }, home.recent)}
      </Shelf>
    {/if}

    {#if home.liked.length}
      <SongShelf
        title="Liked songs"
        songs={songs(home.liked)}
        {playing}
        {library}
        {onqueue}
        onadd={(track) => playlists.choose({ trackId: track.id, title: track.title })}
        onplay={(_, position, chosenSource) => play({ kind: 'liked' }, home.liked, position, chosenSource)}
        onplayall={() => playAll({ kind: 'liked' }, home.liked)}
        allLabel="More"
        onall={() => onshowall('liked')}
      />
    {/if}

    {#if home.playlists.length}
      <Shelf title="Your playlists" allLabel="More" onall={() => onshowall('collections')}>
        {#each home.playlists as playlist (playlist.id)}
          <li class="min-w-0">
            <PlaylistCard {playlist} {onopen} />
          </li>
        {/each}
      </Shelf>
    {/if}

    {#if recommended.because.length}
      <Shelf title="Because you played {recommended.seed}">
        {@render trackCards(null, recommended.because)}
      </Shelf>
    {/if}

    {#if recommended.more.length}
      <SongShelf
        title="More from artists you like"
        songs={songs(recommended.more)}
        {playing}
        {library}
        {onqueue}
        onadd={(track) => playlists.choose({ trackId: track.id, title: track.title })}
        onplay={(_, position, chosenSource) => play(null, recommended.more, position, chosenSource)}
        onplayall={() => playAll(null, recommended.more)}
      />
    {/if}

    {#if recommended.rediscover.length}
      <Shelf title="Rediscover">
        {@render trackCards(null, recommended.rediscover)}
      </Shelf>
    {/if}

    {#if source && bare && recs !== null && noRows}
      <p class="text-ink-faint">Nothing from {SOURCE_NAMES[source]} here yet.</p>
    {/if}
  {/if}
</div>
