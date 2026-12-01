<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import ErrorBanner from './lib/components/ErrorBanner.svelte';
  import MainFrame from './lib/components/MainFrame.svelte';
  import PlayerBar from './lib/components/PlayerBar.svelte';
  import PlaylistPicker from './lib/components/PlaylistPicker.svelte';
  import QueuePanel from './lib/components/QueuePanel.svelte';
  import Sidebar from './lib/components/Sidebar.svelte';
  import Toast from './lib/components/Toast.svelte';
  import { tauriBridge, type QueuePlacement } from './lib/ipc';
  import { shortcutFor } from './lib/shortcuts';
  import { AccountStore } from './lib/stores/account.svelte';
  import { AppStore } from './lib/stores/app.svelte';
  import { CatalogStore } from './lib/stores/catalog.svelte';
  import { LibraryStore } from './lib/stores/library.svelte';
  import { PlayerStore } from './lib/stores/player.svelte';
  import { PlaylistsStore } from './lib/stores/playlists.svelte';
  import { QueueStore } from './lib/stores/queue.svelte';
  import { SoundcloudStore } from './lib/stores/soundcloud.svelte';
  import { SoundcloudImportStore } from './lib/stores/soundcloudImport.svelte';
  import { SpotifyStore } from './lib/stores/spotify.svelte';
  import { providePlayback } from './lib/playback';
  import { provideRadio } from './lib/radio';
  import { SpotifyPlaybackStore } from './lib/stores/spotifyPlayback.svelte';
  import { YoutubeStore } from './lib/stores/youtube.svelte';
  import Home from './routes/Home.svelte';
  import Library from './routes/Library.svelte';
  import Playlist from './routes/Playlist.svelte';
  import HitPage from './routes/HitPage.svelte';
  import Search from './routes/Search.svelte';

  interface Props {
    store?: AppStore;
    catalog?: CatalogStore;
    library?: LibraryStore;
    player?: PlayerStore;
    playlists?: PlaylistsStore;
    queue?: QueueStore;
    account?: AccountStore;
    youtube?: YoutubeStore;
    soundcloud?: SoundcloudStore;
    spotify?: SpotifyStore;
    spotifyAccount?: SpotifyPlaybackStore;
    soundcloudImport?: SoundcloudImportStore;
  }

  let {
    store = new AppStore(tauriBridge),
    catalog = new CatalogStore(tauriBridge),
    library = new LibraryStore(tauriBridge),
    player = new PlayerStore(tauriBridge),
    playlists = new PlaylistsStore(tauriBridge),
    queue = new QueueStore(tauriBridge),
    account = new AccountStore(tauriBridge),
    youtube = new YoutubeStore(tauriBridge),
    soundcloud = new SoundcloudStore(tauriBridge),
    spotify = new SpotifyStore(tauriBridge),
    spotifyAccount = new SpotifyPlaybackStore(tauriBridge),
    soundcloudImport = new SoundcloudImportStore(tauriBridge),
  }: Props = $props();

  // With it, songs still waiting for a match can be played.
  providePlayback(() => spotifyAccount.status?.connected ?? false);
  provideRadio((trackId) => void player.startRadio(trackId));

  const route = $derived(store.navigation?.route);
  const pageKey = $derived(
    route?.view === 'playlist' || route?.view === 'hit' ? `${route.view}/${route.id}` : route?.view,
  );
  const queueOpen = $derived(store.navigation?.queueOpen ?? false);
  /** The stores whose failures the banner shows. */
  const failable = $derived([
    store,
    catalog,
    library,
    player,
    playlists,
    queue,
    account,
    youtube,
    soundcloud,
    spotifyAccount,
  ]);

  /** All of them, so no older error takes the place of a closed one. */
  function clearErrors() {
    for (const source of failable) source.error = null;
  }

  // An error belongs to the page it happened on. This is here because the main
  // frame, with the banner in it, is built anew for each page.
  let errorsPage: string | undefined;
  $effect(() => {
    const now = pageKey;
    untrack(() => {
      if (errorsPage !== undefined && now !== errorsPage) clearErrors();
      errorsPage = now;
    });
  });

  /** Rust decides whether the playlist exists. */
  async function queueTrack(trackId: string, placement: QueuePlacement, title: string) {
    const queued = await player.queueTrack(trackId, placement);
    if (!queued) return;
    player.say(placement === 'next' ? `${title} will play next` : `Added ${title} to the queue`);
  }
  const openPlaylist = (id: string) => void store.navigate({ view: 'playlist', id });

  /** Makes a playlist, then opens it. */
  async function createAndOpen(name: string) {
    const made = await playlists.create(name);
    if (made) openPlaylist(made.id);
  }

  /** Makes a playlist for the song being chosen for, and puts it in. */
  async function createAndAdd(name: string) {
    const picking = playlists.picking;
    const made = await playlists.create(name);
    if (!made) return;
    if (picking && (await playlists.add(made.id, picking.trackId))) {
      player.say(`Added ${picking.title} to ${made.name}`);
    }
    playlists.stopChoosing();
  }

  async function addTo(playlistId: string) {
    const picking = playlists.picking;
    if (picking && (await playlists.add(playlistId, picking.trackId))) {
      const name = playlists.playlists?.find((playlist) => playlist.id === playlistId)?.name;
      player.say(name ? `Added ${picking.title} to ${name}` : `Added ${picking.title} to a playlist`);
    }
    playlists.stopChoosing();
  }

  /** Set by Ctrl+F until the search box has taken the focus. */
  let searchFocusWanted = $state(false);

  function onkeydown(event: KeyboardEvent) {
    const shortcut = shortcutFor(event);
    if (!shortcut) return;
    event.preventDefault();
    switch (shortcut.action) {
      case 'toggle':
        void player.togglePlay();
        break;
      case 'next':
        void player.next();
        break;
      case 'previous':
        void player.previous();
        break;
      case 'seek':
        void player.seekBy(shortcut.deltaMs);
        break;
      case 'volume':
        void player.changeVolume(shortcut.delta);
        break;
      case 'focus-search':
        searchFocusWanted = true;
        if (route?.view !== 'search') void store.navigate({ view: 'search' });
        break;
    }
  }

  onMount(() => {
    const connections = [
      store.connect(),
      catalog.connect(),
      library.connect(),
      playlists.connect(),
      player.connect(),
      account.connect(),
      youtube.connect(),
      soundcloud.connect(),
      spotify.connect(),
      spotifyAccount.connect(),
      soundcloudImport.connect(),
    ];
    return () => {
      for (const connection of connections) void connection.then((disconnect) => disconnect());
    };
  });
</script>

<svelte:window {onkeydown} />

<a class="skip-link" href="#main">Skip to content</a>

<div class="shell" data-queue={queueOpen ? 'open' : undefined}>
  <Sidebar
    playlists={playlists.playlists}
    {route}
    onnavigate={(next) => store.navigate(next)}
    oncreate={(name) => void createAndOpen(name)}
    account={account.status}
    youtube={youtube.status}
    onsignin={() => void account.signIn()}
    ondisconnect={() => void account.disconnect()}
    onresume={() => void youtube.resume()}
    soundcloud={soundcloud.status}
    onsoundcloudlogin={() => void soundcloud.logIn()}
    onsoundclouddisconnect={() => void soundcloud.disconnect()}
    onsoundcloudcheck={() => void soundcloud.check()}
    onsoundcloudresume={() => void soundcloud.resume()}
    spotifyPlayback={spotifyAccount.status}
    onplaybackconnect={() => void spotifyAccount.logIn()}
    onplaybackdisconnect={() => void spotifyAccount.disconnect()}
  />

  <MainFrame view={route?.view} {pageKey}>
    <ErrorBanner sources={failable} loaded={store.navigation !== null} ondismiss={clearErrors} />

    {#if route?.view === 'home'}
      <Home
        {catalog}
        {library}
        onopen={openPlaylist}
        onshowall={(part) => {
          library.part = part;
          void store.navigate({ view: 'library' });
        }}
      />
    {:else if route?.view === 'search'}
      <Search
        {catalog}
        {library}
        {playlists}
        account={account.status}
        youtube={youtube.status}
        soundcloud={soundcloud.status}
        spotifyPlayback={spotifyAccount.status}
        onspotifyconnect={() => void spotifyAccount.logIn()}
        onsignin={() => void account.signIn()}
        onresume={() => void youtube.resume()}
        onsoundcloudlogin={() => void soundcloud.logIn()}
        onsoundcloudresume={() => void soundcloud.resume()}
        onplay={(trackId) => void player.playSearchResult(trackId)}
        onqueue={queueTrack}
        onopen={(hit) => void store.navigate({ view: 'hit', id: hit.id })}
        focusWanted={searchFocusWanted}
        onfocused={() => (searchFocusWanted = false)}
      />
    {:else if route?.view === 'library'}
      <Library
          {playlists}
          {library}
          {spotify}
          {soundcloudImport}
          onopen={openPlaylist}
          onqueue={queueTrack}
        />
    {:else if route?.view === 'playlist'}
      {@const id = route.id}
      <Playlist
        {playlists}
        {library}
        {id}
        matched={spotify.matching?.matched ?? 0}
        onqueue={queueTrack}
      />
    {:else if route?.view === 'hit'}
      {@const id = route.id}
      <HitPage
        {catalog}
        {library}
        {playlists}
        {id}
        onplay={(trackId) => void player.playSearchResult(trackId)}
        onqueue={queueTrack}
        onback={() => void store.navigate({ view: 'search' })}
      />
    {/if}
  </MainFrame>

  {#if queueOpen}
    <QueuePanel {player} {queue} onclose={() => void store.toggleQueue()} />
  {/if}

  <PlayerBar {player} {library} {queueOpen} ontogglequeue={() => void store.toggleQueue()} />
</div>

{#if playlists.picking}
  <PlaylistPicker
    title={playlists.picking.title}
    playlists={playlists.playlists}
    onchoose={(playlistId) => void addTo(playlistId)}
    oncreate={(name) => void createAndAdd(name)}
    onclose={() => playlists.stopChoosing()}
  />
{/if}

<!-- A new notice is a new element, so it is announced again. -->
{#key player.notice}
  {#if player.notice}
    <Toast
      message={player.notice.message}
      info={player.notice.from === 'info'}
      ondismiss={() => player.dismissNotice()}
    />
  {/if}
{/key}
