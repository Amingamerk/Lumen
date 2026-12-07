<script lang="ts">
  import MagnifyingGlassIcon from 'phosphor-svelte/lib/MagnifyingGlassIcon';
  import { onMount } from 'svelte';
  import ConnectNoticeDialog from '../lib/components/ConnectNoticeDialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import GateNotice from '../lib/components/GateNotice.svelte';
  import SearchResults from '../lib/components/SearchResults.svelte';
  import { releasePointerFocus } from '../lib/focus';
  import { countLabel, formatClock } from '../lib/format';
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
  import type { QueuePlacement } from '../lib/ipc';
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
    /** Plays the chosen result. */
    onplay: (trackId: string) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens the page of an album, artist or playlist. */
    onopen: (hit: HitRow) => void;
    /** Ctrl+F asked for the search box. */
    focusWanted: boolean;
    onfocused: () => void;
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
    focusWanted,
    onfocused,
  }: Props = $props();

  let box = $state<HTMLInputElement>();

  const chips: { value: SourceFilter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'youtube', label: 'YouTube' },
    { value: 'soundcloud', label: 'SoundCloud' },
    { value: 'spotify', label: 'Spotify' },
  ];

  const kinds: { value: SearchKind; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'songs', label: 'Songs' },
    { value: 'albums', label: 'Albums' },
    { value: 'artists', label: 'Artists' },
    { value: 'playlists', label: 'Playlists' },
  ];

  /** What is typed and chosen during this visit. Rust remembers what was submitted. */
  let typed = $state.raw<string | null>(null);
  let chosen = $state.raw<SourceFilter | null>(null);
  let chosenKind = $state.raw<SearchKind | null>(null);
  const results = $derived(catalog.search);
  const query = $derived(typed ?? results?.query ?? '');
  const filter = $derived(chosen ?? results?.filter ?? 'all');
  const kind = $derived(chosenKind ?? results?.kind ?? 'all');
  /** Whether this search would ask YouTube Music. */
  const asksYoutube = $derived(results?.filter === 'all' || results?.filter === 'youtube');
  /** Whose type chips show: SoundCloud and Spotify find songs only. */
  const typedSearch = $derived(asksYoutube);

  /** Why YouTube Music cannot be asked, if this search would ask it. */
  const youtubeBlock = $derived.by(() => {
    if (!asksYoutube) return null;
    if (account === 'disconnected' || account === 'expired') return account;
    return youtube && youtube.gate.state !== 'ready' ? 'gate' : null;
  });

  /** The same for SoundCloud, under its own chip. */
  const soundcloudBlock = $derived.by(() => {
    if (results?.filter !== 'soundcloud' || !soundcloud) return null;
    if (soundcloud.account !== 'connected') return soundcloud.account;
    return soundcloud.gate.state !== 'ready' ? 'gate' : null;
  });

  /** The same for Spotify, which is searched on the playback account. */
  const spotifyBlock = $derived.by(() => {
    if (results?.filter !== 'spotify' || !spotifyPlayback) return null;
    if (!spotifyPlayback.connected) return 'disconnected';
    return spotifyPlayback.paused ? 'paused' : null;
  });

  /** Why Spotify search stands still. The pause is playback's too. */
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

  /** Where the services besides YouTube Music stand. */
  const others = $derived(results ? [results.soundcloud, results.spotify] : []);
  /** Their songs keep the page while YouTube Music cannot be asked. */
  const youtubeAlone = $derived(youtubeBlock !== null && !others.includes('results'));
  const found = $derived(
    results?.status === 'results' && !soundcloudBlock && !spotifyBlock && !youtubeAlone
      ? results
      : null,
  );
  /** A block fills the page unless another service still has something to say. */
  const youtubeFills = $derived(
    youtubeBlock !== null &&
      !found &&
      !others.includes('loading') &&
      !others.includes('noResults'),
  );

  type Service = 'youtube' | 'soundcloud' | 'spotify-playback';

  /** The service the page offers to connect for the first time, if any. */
  const offered = $derived.by((): Service | null => {
    if (soundcloudBlock) return soundcloudBlock === 'disconnected' ? 'soundcloud' : null;
    if (spotifyBlock) return spotifyBlock === 'disconnected' ? 'spotify-playback' : null;
    return youtubeFills && youtubeBlock === 'disconnected' ? 'youtube' : null;
  });
  /** Whose notice is open. */
  let asking = $state.raw<Service | null>(null);

  // A notice whose offer left the page does not come back with it.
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

  /** The service whose answer the one status is. */
  const speaker = $derived.by(() => {
    if (results?.youtube === results?.status) return 'YouTube Music';
    return results?.soundcloud === results?.status ? 'SoundCloud' : 'Spotify';
  });

  const SETTINGS_SAYS = 'Settings says why.';
  const SPOTIFY_CHANGED = 'Spotify changed how its web player works; Lumen needs an update';

  /** What one service's trouble adds to a page that shows the other's answer. */
  function trouble(service: string, status: SearchStatus, silent: boolean): string | null {
    if (status === 'loading') return `Searching ${service}…`;
    if (status === 'offline') return `Could not reach ${service}.`;
    if (status === 'unexpected') return `${service} gave an unexpected answer.`;
    // Only Spotify's web player is reported as changed.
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
      // An account that was never connected is not missed.
      trouble('SoundCloud', results.soundcloud, soundcloud?.account === 'disconnected'),
      trouble('Spotify', results.spotify, spotifyPlayback?.connected === false),
    ].filter((note) => note !== null);
  });

  /** What the list says to a screen reader once it arrives: `2 songs, 1 album`. */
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

  // Asks Rust which of the songs on show are liked.
  $effect(() => {
    if (found) {
      void library.watch([...found.tracks, ...(found.top?.songs ?? [])].map((track) => track.id));
    }
  });

  $effect(() => {
    if (!focusWanted || !box) return;
    box.focus();
    box.select();
    onfocused();
  });

  function submit(event: SubmitEvent) {
    event.preventDefault();
    void catalog.submitSearch(query, filter);
  }

  function choose(next: SourceFilter) {
    chosen = next;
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

  <form class="mt-8" role="search" onsubmit={submit}>
    <div class="search-field">
      <MagnifyingGlassIcon size={20} aria-hidden="true" />
      <input
        bind:this={box}
        type="search"
        name="query"
        aria-label="Search for songs"
        placeholder="Search for songs, then press Enter…"
        autocomplete="off"
        spellcheck="false"
        enterkeyhint="search"
        value={query}
        oninput={(event) => (typed = event.currentTarget.value)}
      />
    </div>

    <fieldset class="mt-4 flex flex-wrap gap-2">
      <legend class="sr-only">Source</legend>
      {#each chips as { value, label } (value)}
        <label class="chip">
          <input
            class="sr-only"
            type="radio"
            name="source"
            {value}
            checked={filter === value}
            onchange={() => choose(value)}
          />
          <span translate={value === 'all' ? undefined : 'no'}>{label}</span>
        </label>
      {/each}
    </fieldset>

    {#if typedSearch}
      <fieldset class="mt-3 flex flex-wrap gap-2">
        <legend class="sr-only">Type</legend>
        {#each kinds as { value, label } (value)}
          <label class="chip">
            <input
              class="sr-only"
              type="radio"
              name="type"
              {value}
              checked={kind === value}
              onchange={() => chooseKind(value)}
            />
            <span>{label}</span>
          </label>
        {/each}
      </fieldset>
    {/if}
  </form>

  <p class="sr-only" role="status">{summary}</p>

  <!-- Always there, so what appears in it is announced. -->
  <div aria-live="polite">
    {#if soundcloudBlock === 'disconnected'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Connect SoundCloud to search it">
        Sign in with email, Google, Apple or Facebook.
        <br />
        {@render action('Connect', ask('soundcloud'))}
      </EmptyState>
    {:else if soundcloudBlock === 'expired'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Your SoundCloud session expired">
        Log in again to search SoundCloud.
        <br />
        {@render action('Log in again', onsoundcloudlogin)}
      </EmptyState>
    {:else if soundcloudBlock === 'gate'}
      <div class="mt-8 max-w-xl">
        <GateNotice
          service="SoundCloud"
          gate={soundcloud?.gate}
          check={undefined}
          onresume={onsoundcloudresume}
        />
      </div>
    {:else if spotifyBlock === 'disconnected'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Connect Spotify playback to search it">
        Use a separate free Spotify account, never your main one.
        <br />
        {@render action('Connect', ask('spotify-playback'))}
      </EmptyState>
    {:else if spotifyBlock === 'paused'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Spotify search is paused">
        {spotifyPause}
        {#if spotifyPlayback?.paused?.kind === 'login'}
          <br />
          {@render action('Log in again', onspotifyconnect)}
        {/if}
      </EmptyState>
    {:else if youtubeFills && youtubeBlock === 'disconnected'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Sign in to search YouTube Music">
        Lumen searches with your own account.
        <br />
        {@render action('Sign in', ask('youtube'))}
      </EmptyState>
    {:else if youtubeFills && youtubeBlock === 'expired'}
      <EmptyState Icon={MagnifyingGlassIcon} title="Your session expired">
        Log in again to search YouTube Music.
        <br />
        {@render action('Log in again', onsignin)}
      </EmptyState>
    {:else if youtubeFills}
      <div class="mt-8 max-w-xl">
        <GateNotice gate={youtube?.gate} check={undefined} {onresume} />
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
        <br />
        {@render action('Try again', () => void catalog.submitSearch(results.query, results.filter))}
      </EmptyState>
    {:else if results?.status === 'unexpected'}
      <EmptyState Icon={MagnifyingGlassIcon} title="{speaker} gave an unexpected answer">
        {speaker === 'Spotify' ? 'Three of these pause Spotify search.' : `Three in a row pause ${speaker}.`}
        <br />
        {@render action('Try again', () => void catalog.submitSearch(results.query, results.filter))}
      </EmptyState>
    {:else if results?.status === 'paused'}
      <!-- Only Spotify search stands still like this. -->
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
