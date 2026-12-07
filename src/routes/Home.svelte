<script lang="ts">
  import VinylRecordIcon from 'phosphor-svelte/lib/VinylRecordIcon';
  import { onMount } from 'svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import PlaylistCard from '../lib/components/PlaylistCard.svelte';
  import Shelf from '../lib/components/ui/Shelf.svelte';
  import TrackCard from '../lib/components/TrackCard.svelte';
  import type {
    AccountStatus,
    PlayList,
    SoundcloudStatus,
    SpotifyImport,
    SpotifyPlayback,
    TrackRow,
  } from '../lib/ipc';
  import type { CatalogStore } from '../lib/stores/catalog.svelte';
  import type { LibraryPart, LibraryStore } from '../lib/stores/library.svelte';

  interface Props {
    catalog: CatalogStore;
    library: LibraryStore;
    account: AccountStatus | null;
    soundcloud: SoundcloudStatus | null;
    spotify: SpotifyImport | null;
    spotifyPlayback: SpotifyPlayback | null;
    onsettings: () => void;
    onopen: (id: string) => void;
    /** Opens the Library on this tab. */
    onshowall: (part: LibraryPart) => void;
  }

  let {
    catalog,
    library,
    account,
    soundcloud,
    spotify,
    spotifyPlayback,
    onsettings,
    onopen,
    onshowall,
  }: Props = $props();

  onMount(() => {
    void catalog.loadHome();
    void catalog.loadRecs();
  });

  const home = $derived(catalog.home);
  const recs = $derived(catalog.recs);

  /** The recommendation rows that have something to show. */
  const recommended = $derived.by(() => {
    if (!recs) return [];
    const { because, more, rediscover } = recs;
    return [
      ...(because ? [{ title: `Because you played ${because.seed}`, cards: because.tracks }] : []),
      { title: 'More from artists you like', cards: more },
      { title: 'Rediscover', cards: rediscover },
    ].filter((row) => row.cards.length);
  });

  const bare = $derived(
    home !== null && !home.recent.length && !home.liked.length && !home.playlists.length,
  );
  // Known only once the rows have answered, so the message does not show and then vanish.
  const empty = $derived(bare && recs !== null && !recommended.length);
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
  const showEmpty = $derived(empty && (servicesLoaded || serviceConnected));

  /** Queues a recommendation row and plays from the card pressed. */
  function playRow(cards: TrackRow[], position: number) {
    const ids = cards.map((card) => card.id);
    void library.play({ kind: 'row', ids }, position, ids[position]);
  }

  const songShelves = $derived(
    home
      ? ([
          { title: 'Recently played', cards: home.recent, list: { kind: 'recent' }, part: 'recent' },
          { title: 'Liked songs', cards: home.liked, list: { kind: 'liked' }, part: 'liked' },
        ] as const satisfies readonly {
          title: string;
          cards: unknown;
          list: PlayList;
          part: LibraryPart;
        }[])
      : [],
  );
</script>

<div class="page">
  <h1 class="page-title">Home</h1>
  {#if showEmpty}
    {#if !serviceConnected}
      <EmptyState Icon={VinylRecordIcon} title="Welcome to Lumen">
        One library and queue across YouTube Music, SoundCloud and Spotify.
        <br />
        <button type="button" class="chip mt-4" onclick={onsettings}>Connect a service</button>
      </EmptyState>
    {:else}
      <EmptyState Icon={VinylRecordIcon} title="Nothing to play yet">
        Search for a song and play it. Your recent songs, likes and playlists will gather here.
      </EmptyState>
    {/if}
  {:else if home}
    <div class="mt-8 flex flex-col gap-6">
      {#each songShelves as { title, cards, list, part } (title)}
        {#if cards.length}
          <Shelf {title} onall={() => onshowall(part)}>
            {#each cards as track, position (track.id)}
              <li class="min-w-0">
                <TrackCard {track} onplay={() => void library.play(list, position, track.id)} />
              </li>
            {/each}
          </Shelf>
        {/if}
      {/each}
      {#if home.playlists.length}
        <Shelf title="Your playlists" onall={() => onshowall('collections')}>
          {#each home.playlists as playlist (playlist.id)}
            <li class="min-w-0">
              <PlaylistCard {playlist} {onopen} />
            </li>
          {/each}
        </Shelf>
      {/if}
      {#each recommended as { title, cards } (title)}
        <Shelf {title}>
          {#each cards as track, position (track.id)}
            <li class="min-w-0">
              <TrackCard {track} onplay={() => playRow(cards, position)} />
            </li>
          {/each}
        </Shelf>
      {/each}
    </div>
  {/if}
</div>
