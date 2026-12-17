<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import AppShell from './lib/components/AppShell.svelte';
  import ErrorBanner from './lib/components/ErrorBanner.svelte';
  import MainFrame from './lib/components/MainFrame.svelte';
  import PlayerBar from './lib/components/PlayerBar.svelte';
  import MiniPlayer from './lib/components/MiniPlayer.svelte';
  import PlaylistPicker from './lib/components/PlaylistPicker.svelte';
  import QueuePanel from './lib/components/QueuePanel.svelte';
  import NowPlayingView from './lib/components/NowPlayingView.svelte';
  import Sidebar from './lib/components/Sidebar.svelte';
  import Toast from './lib/components/Toast.svelte';
  import TopBar from './lib/components/TopBar.svelte';
  import UpdateNotice from './lib/components/UpdateNotice.svelte';
  import { gateCause, provideDismissals } from './lib/dismissed.svelte';
  import { shortcutFor } from './lib/shortcuts';
  import Home from './routes/Home.svelte';
  import Library from './routes/Library.svelte';
  import Playlist from './routes/Playlist.svelte';
  import HitPage from './routes/HitPage.svelte';
  import Settings from './routes/Settings.svelte';
  import Search from './routes/Search.svelte';
  import type { AppProps } from './lib/appActions';
  import { createAppActions } from './lib/appActions';
  import { AppStore } from './lib/stores/app.svelte';
  import { AboutStore } from './lib/stores/about.svelte';
  import { BackupsStore } from './lib/stores/backups.svelte';
  import { CatalogStore } from './lib/stores/catalog.svelte';
  import { LibraryStore, type LibraryPart } from './lib/stores/library.svelte';
  import { PlayerStore } from './lib/stores/player.svelte';
  import { PlaylistsStore } from './lib/stores/playlists.svelte';
  import { QueueStore } from './lib/stores/queue.svelte';
  import { AccountStore } from './lib/stores/account.svelte';
  import { YoutubeStore } from './lib/stores/youtube.svelte';
  import { SoundcloudStore } from './lib/stores/soundcloud.svelte';
  import { SpotifyStore } from './lib/stores/spotify.svelte';
  import { SpotifyPlaybackStore } from './lib/stores/spotifyPlayback.svelte';
  import { SoundcloudImportStore } from './lib/stores/soundcloudImport.svelte';
  import { YoutubeImportStore } from './lib/stores/youtubeImport.svelte';
  import { UpdateReport } from './lib/libraryUpdate';
  import { LogsStore } from './lib/stores/logs.svelte';
  import { UpdatesStore } from './lib/stores/updates.svelte';
  import { TrayStore } from './lib/stores/tray.svelte';
  import { ReleaseStore } from './lib/stores/release.svelte';
  import { PanelsStore } from './lib/stores/panels.svelte';
  import { MiniPlayerStore } from './lib/stores/miniPlayer.svelte';
  import { providePlayback, provideSwitchedOff } from './lib/playback';
  import { provideNowPlaying } from './lib/nowPlaying';
  import { provideRadio } from './lib/radio';
  import { tauriBridge } from './lib/ipc';

  let {
    about = new AboutStore(tauriBridge),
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
    youtubeImport = new YoutubeImportStore(tauriBridge),
    updates = new UpdatesStore(tauriBridge),
    tray = new TrayStore(tauriBridge),
    backups = new BackupsStore(tauriBridge),
    logs = new LogsStore(tauriBridge),
    release = new ReleaseStore(tauriBridge),
    panels = new PanelsStore(tauriBridge),
    mini = new MiniPlayerStore(tauriBridge),
  }: AppProps = $props();

  // With it, songs still waiting for a match can be played.
  providePlayback(() => spotifyAccount.playable);
  provideSwitchedOff(() => spotifyAccount.webPlayback === false);
  provideRadio((trackId) => void player.startRadio(trackId));
  provideNowPlaying(() => {
    const state = player.state;
    return state?.current
      ? { trackId: state.current.track.id, playing: state.status === 'playing' }
      : null;
  });

  const route = $derived(store.navigation?.route);
  let nowPlayingOpen = $state(false);
  $effect(() => {
    if (!player.state?.current) nowPlayingOpen = false;
  });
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
    updates,
    logs,
    about,
    release,
    panels,
    mini,
  ]);

  /** Sessions that are over, each with its own login. Never the Spotify import. */
  const expired = $derived([
    ...(account.status === 'expired'
      ? [{ service: 'YouTube Music' as const, onlogin: () => void account.signIn() }]
      : []),
    ...(soundcloud.status?.account === 'expired'
      ? [{ service: 'SoundCloud' as const, onlogin: () => void soundcloud.logIn() }]
      : []),
    ...(spotifyAccount.status?.connected && spotifyAccount.status.paused?.kind === 'login'
      ? [{ service: 'Spotify playback' as const, onlogin: () => void spotifyAccount.logIn() }]
      : []),
  ]);

  const dismissals = provideDismissals();

  // A closed notice returns when its cause does. Watched here, because the
  // notices themselves come and go with the pages.
  $effect(() => {
    const logins = new Set<string>(expired.map((e) => e.service));
    const causes: [string, string | null][] = [
      ...['YouTube Music', 'SoundCloud', 'Spotify playback'].map(
        (service): [string, string | null] => [
          `login:${service}`,
          logins.has(service) ? 'expired' : null,
        ],
      ),
      ['gate:YouTube Music', gateCause(youtube.status?.gate)],
      ['gate:SoundCloud', gateCause(soundcloud.status?.gate)],
      ['library:problem', library.summary?.problem ?? null],
    ];
    untrack(() => {
      for (const [key, cause] of causes) dismissals.keep(key, cause);
    });
  });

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

  const {
    queueTrack,
    openPlaylist,
    createAndOpen,
    createAndAdd,
    addTo,
  } = createAppActions(() => player, () => playlists, () => store);

  /** Where every service is connected; prompts elsewhere send the user here. */
  const openSettings = () => void store.navigate({ view: 'settings' });

  /** How many songs each list of liked songs holds, for the library panel. */
  const liked = $derived({
    lumen: library.summary?.likedCount ?? 0,
    spotify: spotify.status?.imported ?? 0,
    soundcloud: soundcloudImport.status?.imported ?? 0,
    youtube: youtubeImport.status?.imported ?? 0,
  });

  /** Opens one tab of the Library page. */
  function showLibrary(part: LibraryPart) {
    library.go(part);
    void store.navigate({ view: 'library' });
  }

  let searchbar = $state<TopBar>();
  /** Search and the page one of its hits opened are one visit. */
  const searching = $derived(route?.view === 'search' || route?.view === 'hit');

  // The search field is on every page, so what a visit typed is dropped when it ends.
  $effect(() => {
    const view = route?.view;
    untrack(() => {
      if (view && !searching) catalog.forgetDraft();
    });
  });

  function openSearch() {
    if (route?.view !== 'search') void store.navigate({ view: 'search' });
  }

  /** Typing in the search field opens Search from wherever the user is. */
  function type(value: string) {
    catalog.typed = value;
    if (value) openSearch();
  }

  function search() {
    // Elsewhere an empty field only opens Search, and leaves its last results.
    if (searching || catalog.typed) void catalog.submitDraft();
    openSearch();
  }

  /** The shortcuts the mini player has no page for. */
  const PAGE_SHORTCUTS = new Set(['focus-search', 'back', 'forward']);

  /** The side buttons of a mouse walk the route history too. */
  function onmouseup(event: MouseEvent) {
    if (event.button !== 3 && event.button !== 4) return;
    event.preventDefault();
    if (mini.on) return;
    // A dialog keeps the page behind it where it is, as the keyboard shortcuts do.
    if (document.querySelector('[aria-modal="true"]')) return;
    void (event.button === 3 ? store.back() : store.forward());
  }

  function onkeydown(event: KeyboardEvent) {
    const shortcut = shortcutFor(event);
    if (!shortcut) return;
    event.preventDefault();
    if (mini.on && PAGE_SHORTCUTS.has(shortcut.action)) return;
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
        searchbar?.focusSearch();
        openSearch();
        break;
      case 'back':
        void store.back();
        break;
      case 'forward':
        void store.forward();
        break;
    }
  }

  // What an update changed is told in one notice, wherever the user is.
  const updateReport = new UpdateReport((message) => player.say(message));

  onMount(() => {
    youtubeImport.onstatus = (status) => updateReport.see('youtube', status);
    soundcloudImport.onstatus = (status) => updateReport.see('soundcloud', status);
    spotify.onstatus = (status) => updateReport.see('spotify', status);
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
      youtubeImport.connect(),
      release.connect(),
      panels.connect(),
      mini.connect(),
      backups.connect({ say: (message) => player.say(message), warn: (message) => player.warn(message) }),
    ];
    return () => {
      for (const connection of connections) void connection.then((disconnect) => disconnect());
    };
  });
</script>

<svelte:window {onkeydown} {onmouseup} />

{#if !mini.on}
  <a class="skip-link" href="#main">Skip to content</a>
{/if}

{#snippet sidebar()}
  <Sidebar
    playlists={playlists.playlists}
    {route}
    onnavigate={(next) => store.navigate(next)}
    oncreate={(name) => void createAndOpen(name)}
    collapsed={panels.collapsed}
    ontoggle={() => void panels.toggleCollapsed()}
    {liked}
    artists={library.artists}
    onwantartists={() => void library.loadArtists()}
    onartist={(name) => {
      catalog.typed = name;
      search();
    }}
    onliked={showLibrary}
  />
{/snippet}

{#snippet mainView()}
  <MainFrame view={route?.view} {pageKey}>
    {#snippet topbar()}
      <TopBar
        bind:this={searchbar}
        canGoBack={store.navigation?.canGoBack ?? false}
        canGoForward={store.navigation?.canGoForward ?? false}
        onback={() => void store.back()}
        onforward={() => void store.forward()}
        query={catalog.typed ?? (searching ? (catalog.search?.query ?? '') : '')}
        ontype={type}
        onsubmit={search}
        inSettings={route?.view === 'settings'}
        onsettings={openSettings}
      />
    {/snippet}

    <ErrorBanner
      sources={failable}
      {expired}
      loaded={store.navigation !== null}
      ondismiss={clearErrors}
    />
    {#if release.update}
      <UpdateNotice
        version={release.update.version}
        onview={() => void release.view()}
        ondismiss={() => release.dismiss()}
      />
    {/if}

    {#if route?.view === 'home'}
      <Home
        {catalog}
        {library}
        account={account.status}
        soundcloud={soundcloud.status}
        spotify={spotify.status}
        spotifyPlayback={spotifyAccount.status}
        playing={player.state?.current?.track.id ?? null}
        onsettings={openSettings}
        onopen={openPlaylist}
        onshowall={showLibrary}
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
        onsettings={openSettings}
        onplay={(trackId, source) => void player.playSearchResult(trackId, source)}
        onqueue={queueTrack}
        onopen={(hit) => void store.navigate({ view: 'hit', id: hit.id })}
      />
    {:else if route?.view === 'library'}
      <Library
          {playlists}
          {library}
          {spotify}
          {soundcloudImport}
          {youtubeImport}
          account={account.status}
          soundcloud={soundcloud.status}
          artists={library.artists}
          onwantartists={() => void library.loadArtists()}
          onartist={(name) => {
            catalog.typed = name;
            search();
          }}
          onopen={openPlaylist}
          onqueue={queueTrack}
          onsettings={openSettings}
        />
    {:else if route?.view === 'settings'}
      <Settings {account} {youtube} {soundcloud} {spotify} {spotifyAccount} {updates} {tray} {backups} {logs} {about} />
    {:else if route?.view === 'playlist'}
      {@const id = route.id}
      <Playlist
        {playlists}
        {library}
        {id}
        matched={spotify.matching?.matched ?? 0}
        shuffle={player.state?.shuffle ?? false}
        onshuffle={() => void player.toggleShuffle()}
        onqueue={queueTrack}
      />
    {:else if route?.view === 'hit'}
      {@const id = route.id}
      <HitPage
        {catalog}
        {library}
        {playlists}
        {id}
        shuffle={player.state?.shuffle ?? false}
        onshuffle={() => void player.toggleShuffle()}
        onplay={(position, trackId, source, album) =>
          void player.playHitPage(id, position, trackId, source, album)}
        onqueue={queueTrack}
        onback={() => void store.navigate({ view: 'search' })}
        onsettings={openSettings}
      />
    {/if}
  </MainFrame>
{/snippet}

{#snippet queuePanel()}
  <QueuePanel {player} {queue} onclose={() => void store.toggleQueue()} />
{/snippet}

{#snippet playerBar()}
  <PlayerBar
    {player}
    {library}
    {queueOpen}
    {nowPlayingOpen}
    ontogglequeue={() => void store.toggleQueue()}
    ontogglenowplaying={player.state?.current ? () => (nowPlayingOpen = !nowPlayingOpen) : undefined}
  />
{/snippet}

<!-- The mini player is the whole window; Rust has shrunk it. -->
{#if mini.on}
  <MiniPlayer {player} {mini} />
{:else}
  {#if nowPlayingOpen}
    <NowPlayingView
      {player}
      {queue}
      {library}
      onclose={() => (nowPlayingOpen = false)}
    />
  {/if}

  <AppShell
    {panels}
    left={sidebar}
    main={mainView}
    right={queueOpen ? queuePanel : undefined}
    player={playerBar}
  />

  {#if playlists.picking}
    <PlaylistPicker
      title={playlists.picking.title}
      playlists={playlists.playlists}
      onchoose={(playlistId) => void addTo(playlistId)}
      oncreate={(name) => void createAndAdd(name)}
      onclose={() => playlists.stopChoosing()}
    />
  {/if}
{/if}

<!-- A new notice is a new element, so it is announced again. The mini player shows it too. -->
{#key player.notice}
  {#if player.notice}
    <Toast
      message={player.notice.message}
      info={player.notice.from === 'info'}
      ondismiss={() => player.dismissNotice()}
    />
  {/if}
{/key}
