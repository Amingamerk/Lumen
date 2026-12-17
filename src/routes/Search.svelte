<script lang="ts">
  import MagnifyingGlassIcon from 'phosphor-svelte/lib/MagnifyingGlassIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { onMount } from 'svelte';
  import ConnectNoticeDialog from '../lib/components/ConnectNoticeDialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import GateNotice from '../lib/components/GateNotice.svelte';
  import SearchResults from '../lib/components/SearchResults.svelte';
  import Chip from '../lib/components/ui/Chip.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import { releasePointerFocus } from '../lib/focus';
  import { countLabel, formatClock } from '../lib/format';
  import { SOURCE_NAMES } from '../lib/sources';
  import type {
    AccountStatus,
    HitRow,
    SearchKind,
    SearchStatus,
    ServiceStatus,
    SoundcloudStatus,
    SourceFilter,
    SpotifyPlayback,
  } from '../lib/ipc';
  import type { CatalogStore } from '../lib/stores/catalog.svelte';
  import type { LibraryStore } from '../lib/stores/library.svelte';
  import type { QueuePlacement, SourceKind } from '../lib/ipc';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';

  interface Props {
    catalog: CatalogStore;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** `null` until Rust has said. */
    account: AccountStatus | null;
    /** `null` until Rust has said. */
    youtube: ServiceStatus | null;
    /** `null` until Rust has said. */
    soundcloud: SoundcloudStatus | null;
    /** The playback account Spotify is searched on; `null` until Rust has said. */
    spotifyPlayback: SpotifyPlayback | null;
    onspotifyconnect: () => void;
    onsignin: () => void;
    onresume: () => void;
    onsoundcloudlogin: () => void;
    onsoundcloudresume: () => void;
    /** Opens Settings, where the accounts are. */
    onsettings: () => void;
    /** Plays the chosen result, from the source picked if one was. */
    onplay: (trackId: string, source?: SourceKind) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens the page of an album, artist or playlist. */
    onopen: (hit: HitRow) => void;
  }

  let {
    catalog,
    library,
    playlists,
    account,
    youtube,
    soundcloud,
    spotifyPlayback,
    onspotifyconnect,
    onsignin,
    onresume,
    onsoundcloudlogin,
    onsoundcloudresume,
    onsettings,
    onplay,
    onqueue,
    onopen,
  }: Props = $props();

  const chips: { value: SourceFilter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'youtube', label: SOURCE_NAMES.youtube },
    { value: 'soundcloud', label: SOURCE_NAMES.soundcloud },
    { value: 'spotify', label: SOURCE_NAMES.spotify },
  ];

  const kinds: { value: SearchKind; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'songs', label: 'Songs' },
    { value: 'albums', label: 'Albums' },
    { value: 'artists', label: 'Artists' },
    { value: 'playlists', label: 'Playlists' },
  ];

  let chosenKind = $state.raw<SearchKind | null>(null);
  const results = $derived(catalog.search);
  const filter = $derived(catalog.filter);
  const kind = $derived(chosenKind ?? results?.kind ?? 'all');
  const asksYoutube = $derived(results?.filter === 'all' || results?.filter === 'youtube');
  const typedSearch = $derived(asksYoutube);

  let dismissedSoundcloud = $state(false);
  let dismissedSpotify = $state(false);
  let dismissedYoutube = $state(false);

  // A notice closed for one search is back for the next: a different filter or query.
  $effect.pre(() => {
    void [results?.filter, results?.query];
    dismissedSoundcloud = false;
    dismissedSpotify = false;
    dismissedYoutube = false;
  });

  const youtubeBlock = $derived.by(() => {
    if (!asksYoutube) return null;
    if (account === 'disconnected' || account === 'expired') return account;
    return youtube && youtube.gate.state !== 'ready' ? 'gate' : null;
  });

  const soundcloudBlock = $derived.by(() => {
    if (results?.filter !== 'soundcloud' || !soundcloud) return null;
    if (soundcloud.account !== 'connected') return soundcloud.account;
    return soundcloud.gate.state !== 'ready' ? 'gate' : null;
  });

  const spotifyBlock = $derived.by(() => {
    if (results?.filter !== 'spotify' || !spotifyPlayback) return null;
    if (!spotifyPlayback.connected) return 'disconnected';
    return spotifyPlayback.paused ? 'paused' : null;
  });

  const spotifyPause = $derived.by(() => {
    const paused = spotifyPlayback?.paused;
    switch (paused?.kind) {
      case 'until':
        return `It starts again at ${formatClock(paused.untilMs)}.`;
      case 'login':
        return 'Log in again to search Spotify.';
      case 'history':
        return 'Lumen cannot keep its pacing history.';
      default:
        return '';
    }
  });

  const others = $derived(results ? [results.soundcloud, results.spotify] : []);
  const youtubeAlone = $derived(youtubeBlock !== null && !others.includes('results'));
  const found = $derived(
    results?.status === 'results' && !soundcloudBlock && !spotifyBlock && !youtubeAlone
      ? results
      : null,
  );
  const youtubeFills = $derived(
    youtubeBlock !== null &&
      !found &&
      !others.includes('loading') &&
      !others.includes('noResults'),
  );

  type Service = 'youtube' | 'soundcloud' | 'spotify-playback';

  const offered = $derived.by((): Service | null => {
    if (soundcloudBlock) return soundcloudBlock === 'disconnected' ? 'soundcloud' : null;
    if (spotifyBlock) return spotifyBlock === 'disconnected' ? 'spotify-playback' : null;
    return youtubeFills && youtubeBlock === 'disconnected' ? 'youtube' : null;
  });
  let asking = $state.raw<Service | null>(null);

  $effect(() => {
    if (asking !== offered) asking = null;
  });

  function ask(service: Service) {
    return (event: MouseEvent) => {
      releasePointerFocus(event);
      asking = service;
    };
  }

  function connect(service: Service) {
    asking = null;
    if (service === 'youtube') onsignin();
    else if (service === 'soundcloud') onsoundcloudlogin();
    else onspotifyconnect();
  }

  const speaker = $derived.by(() => {
    if (results?.youtube === results?.status) return 'YouTube Music';
    return results?.soundcloud === results?.status ? 'SoundCloud' : 'Spotify';
  });

  const SETTINGS_SAYS = 'Settings says why.';
  const SPOTIFY_CHANGED = 'Spotify changed how its web player works; Lumen needs an update';

  function trouble(service: string, status: SearchStatus, silent: boolean): string | null {
    if (status === 'loading') return `Searching ${service}…`;
    if (status === 'offline') return `Could not reach ${service}.`;
    if (status === 'unexpected') return `${service} gave an unexpected answer.`;
    if (status === 'changed') return `${SPOTIFY_CHANGED}.`;
    if (status === 'paused') {
      return `${service} search is paused after repeated errors. Restart Lumen to search again.`;
    }
    return status === 'blocked' && !silent
      ? `${service} is not searched right now. ${SETTINGS_SAYS}`
      : null;
  }

  const notes = $derived.by(() => {
    if (results?.filter !== 'all' || !(found || results.status === 'noResults')) return [];
    return [
      trouble('YouTube Music', youtubeBlock ? 'blocked' : results.youtube, false),
      trouble('SoundCloud', results.soundcloud, soundcloud?.account === 'disconnected'),
      trouble('Spotify', results.spotify, spotifyPlayback?.connected === false),
    ].filter((note) => note !== null);
  });

  const summary = $derived(
    found
      ? [
          countLabel(found.tracks.length, 'song', 'songs'),
          countLabel(found.albums.length, 'album', 'albums'),
          countLabel(found.artists.length, 'artist', 'artists'),
          countLabel(found.playlists.length, 'playlist', 'playlists'),
        ]
          .filter((part) => !part.startsWith('0 '))
          .join(', ')
      : '',
  );

  onMount(() => void catalog.openSearch());

  $effect(() => {
    if (found) {
      void library.watch([...found.tracks, ...(found.top?.songs ?? [])].map((track) => track.id));
    }
  });

  function choose(next: SourceFilter) {
    catalog.chosenFilter = next;
    void catalog.setSearchFilter(next);
  }

  function chooseKind(next: SearchKind) {
    chosenKind = next;
    void catalog.setSearchKind(next);
  }
</script>

{#snippet action(label: string, run: (event: MouseEvent) => void)}
  <button type="button" class="chip mt-4" onclick={run}>{label}</button>
{/snippet}

<div class="page">
  <h1 class="page-title">Search</h1>

  <div class="search-filters mt-6">
    <fieldset class="search-filter-row">
      <legend class="sr-only">Source</legend>
      <span class="search-filter-label" aria-hidden="true">Source</span>
      <div class="flex flex-wrap gap-2">
        {#each chips as { value, label } (value)}
          <Chip name="source" {value} selected={filter === value} onselect={() => choose(value)}>
            <span translate={value === 'all' ? undefined : 'no'}>{label}</span>
          </Chip>
        {/each}
      </div>
    </fieldset>

    {#if typedSearch}
      <fieldset class="search-filter-row search-type-row">
        <legend class="sr-only">Type</legend>
        <span class="search-filter-label" aria-hidden="true">Type</span>
        <div class="flex flex-wrap gap-2">
          {#each kinds as { value, label } (value)}
            <Chip name="type" {value} selected={kind === value} onselect={() => chooseKind(value)}>
              <span>{label}</span>
            </Chip>
          {/each}
        </div>
      </fieldset>
    {/if}
  </div>

  <p class="sr-only" role="status">{summary}</p>

  <div aria-live="polite">
    {#if soundcloudBlock === 'disconnected' && !dismissedSoundcloud}
      <div class="inline-notice">
        <div class="flex items-start justify-between gap-4">
          <div>
            <h2 class="font-semibold text-lg">Connect SoundCloud to search it</h2>
            <p class="text-ink-faint text-sm mt-1">Sign in with email, Google, Apple or Facebook.</p>
            {@render action('Connect', ask('soundcloud'))}
          </div>
          <IconButton label="Dismiss SoundCloud notice" size="sm" onclick={() => dismissedSoundcloud = true}>
            <XIcon size={16} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
    {:else if soundcloudBlock === 'expired' && !dismissedSoundcloud}
      <div class="inline-notice">
        <div class="flex items-start justify-between gap-4">
          <div>
            <h2 class="font-semibold text-lg">Your SoundCloud session expired</h2>
            <p class="text-ink-faint text-sm mt-1">Log in again to search SoundCloud.</p>
            {@render action('Log in again', onsoundcloudlogin)}
          </div>
          <IconButton label="Dismiss SoundCloud notice" size="sm" onclick={() => dismissedSoundcloud = true}>
            <XIcon size={16} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
    {:else if soundcloudBlock === 'gate'}
      <div class="mt-8 max-w-xl">
        <GateNotice
          service="SoundCloud"
          gate={soundcloud?.gate}
          check={undefined}
          onresume={onsoundcloudresume}
          closable
        />
      </div>
    {:else if spotifyBlock === 'disconnected' && !dismissedSpotify}
      <div class="inline-notice">
        <div class="flex items-start justify-between gap-4">
          <div>
            <h2 class="font-semibold text-lg">Connect Spotify playback to search it</h2>
            <p class="text-ink-faint text-sm mt-1">Use a separate free Spotify account, never your main one.</p>
            {@render action('Connect', ask('spotify-playback'))}
          </div>
          <IconButton label="Dismiss Spotify notice" size="sm" onclick={() => dismissedSpotify = true}>
            <XIcon size={16} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
    {:else if spotifyBlock === 'paused' && !dismissedSpotify}
      <div class="inline-notice">
        <div class="flex items-start justify-between gap-4">
          <div>
            <h2 class="font-semibold text-lg">Spotify search is paused</h2>
            <p class="text-ink-faint text-sm mt-1">{spotifyPause}</p>
            {#if spotifyPlayback?.paused?.kind === 'login'}
              {@render action('Log in again', onspotifyconnect)}
            {/if}
          </div>
          <IconButton label="Dismiss Spotify notice" size="sm" onclick={() => dismissedSpotify = true}>
            <XIcon size={16} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
    {:else if youtubeFills && youtubeBlock === 'disconnected' && !dismissedYoutube}
      <div class="inline-notice">
        <div class="flex items-start justify-between gap-4">
          <div>
            <h2 class="font-semibold text-lg">Sign in to search YouTube Music</h2>
            <p class="text-ink-faint text-sm mt-1">Lumen searches with your own account.</p>
            {@render action('Sign in', ask('youtube'))}
          </div>
          <IconButton label="Dismiss YouTube notice" size="sm" onclick={() => dismissedYoutube = true}>
            <XIcon size={16} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
    {:else if youtubeFills && youtubeBlock === 'expired' && !dismissedYoutube}
      <div class="inline-notice">
        <div class="flex items-start justify-between gap-4">
          <div>
            <h2 class="font-semibold text-lg">Your session expired</h2>
            <p class="text-ink-faint text-sm mt-1">Log in again to search YouTube Music.</p>
            {@render action('Log in again', onsignin)}
          </div>
          <IconButton label="Dismiss YouTube notice" size="sm" onclick={() => dismissedYoutube = true}>
            <XIcon size={16} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
    {:else if youtubeFills}
      <div class="mt-8 max-w-xl">
        <GateNotice gate={youtube?.gate} check={undefined} {onresume} closable />
      </div>
    {:else if results?.status === 'idle' || results?.status === 'blocked'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Press Enter to search">
        Type a song or an artist.
      </EmptyState>
    {:else if results?.status === 'loading'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Searching {speaker}…">
        This takes a moment.
      </EmptyState>
    {:else if results?.status === 'noResults'}
      <EmptyState Icon={MagnifyingGlassIcon} title="No matches for “{results.query.trim()}”">
        Check the spelling, or try fewer words.
      </EmptyState>
    {:else if results?.status === 'offline'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Could not reach {speaker}">
        Check your internet connection.
        {#snippet actions()}
          <button
            type="button"
            class="chip"
            onclick={() => void catalog.submitSearch(results.query, results.filter)}
          >
            Try again
          </button>
        {/snippet}
      </EmptyState>
    {:else if results?.status === 'unexpected'}
      <EmptyState Icon={MagnifyingGlassIcon} title="{speaker} gave an unexpected answer">
        {speaker === 'Spotify' ? 'Three of these pause Spotify search.' : `Three in a row pause ${speaker}.`}
        {#snippet actions()}
          <button
            type="button"
            class="chip"
            onclick={() => void catalog.submitSearch(results.query, results.filter)}
          >
            Try again
          </button>
        {/snippet}
      </EmptyState>
    {:else if results?.status === 'paused'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Spotify search is paused">
        It gave an unexpected answer three times. Songs still play. Restart Lumen to search again.
      </EmptyState>
    {:else if results?.status === 'changed'}
      <EmptyState Icon={MagnifyingGlassIcon} title={SPOTIFY_CHANGED}>
        Spotify search is off until then.
      </EmptyState>
    {/if}
    {#each notes as note (note)}
      <p class="account-note mt-4">{note}</p>
    {/each}
    {#if notes.some((note) => note.endsWith(SETTINGS_SAYS))}
      {@render action('Open Settings', onsettings)}
    {/if}
  </div>

  {#if found}
    <SearchResults found={found} {library} {playlists} {onplay} {onqueue} {onopen} />
  {/if}

  {#if asking && asking === offered}
    {@const service = asking}
    <ConnectNoticeDialog
      {service}
      onconfirm={() => connect(service)}
      oncancel={() => (asking = null)}
    />
  {/if}
</div>

<style>
  .search-filters {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .search-filter-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }

  .search-type-row {
    padding-top: 10px;
    border-top: 1px solid var(--color-edge);
  }

  .search-filter-label {
    min-width: 3.5rem;
    font-size: var(--text-table);
    font-weight: 600;
    color: var(--color-ink-faint);
  }

  .inline-notice {
    background: var(--color-raise);
    border-radius: var(--radius-card);
    padding: 16px 20px;
    margin-top: 16px;
    border: 1px solid var(--color-edge);
  }
</style>
