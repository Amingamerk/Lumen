<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import AppShell from './lib/components/AppShell.svelte';
  import ErrorBanner from './lib/components/ErrorBanner.svelte';
  import MainFrame from './lib/components/MainFrame.svelte';
  import PlayerBar from './lib/components/PlayerBar.svelte';
  import DeletePlaylistDialog from './lib/components/DeletePlaylistDialog.svelte';
  import Sidebar from './lib/components/Sidebar.svelte';
  import Toast from './lib/components/Toast.svelte';
  import TopBar from './lib/components/TopBar.svelte';
  import UpdateNotice from './lib/components/UpdateNotice.svelte';
  import WindowControls from './lib/components/WindowControls.svelte';
  import { gateCause, provideDismissals } from './lib/dismissed.svelte';
  import { preloadWhenIdle } from './lib/idlePreload';
  import { lazy } from './lib/lazy.svelte';
  import { shortcutFor } from './lib/shortcuts';
  import Home from './routes/Home.svelte';
  import type { AppProps } from './lib/appActions';
  import { createAppActions } from './lib/appActions';
  import type { LibraryPart } from './lib/stores/library.svelte';
  import {
    connectAppStores,
    createAppStores,
    failableStores,
  } from './lib/stores/registry.svelte';
  import { UpdateReport } from './lib/libraryUpdate';
  import { providePlayback, provideSwitchedOff } from './lib/playback';
  import { provideNowPlaying } from './lib/nowPlaying';
  import { provideRadio } from './lib/radio';
  import { tauriBridge } from './lib/ipc';

  // Rarely opened, so not part of the first load.
  const settingsPage = lazy(() => import('./routes/Settings.svelte'));
  const hitPage = lazy(() => import('./routes/HitPage.svelte'));
  const nowPlayingView = lazy(() => import('./lib/components/NowPlayingView.svelte'));
  const discoverPage = lazy(() => import('./routes/Discover.svelte'));
  const libraryPage = lazy(() => import('./routes/Library.svelte'));
  const playlistPage = lazy(() => import('./routes/Playlist.svelte'));
  const searchPage = lazy(() => import('./routes/Search.svelte'));
  const queuePanelView = lazy(() => import('./lib/components/QueuePanel.svelte'));
  const miniPlayerView = lazy(() => import('./lib/components/MiniPlayer.svelte'));
  const playlistPicker = lazy(() => import('./lib/components/PlaylistPicker.svelte'));

  let props: AppProps = $props();
  const stores = untrack(() => createAppStores(tauriBridge, props));
  const {
    about,
    store,
    audioSettings,
    catalog,
    library,
    player,
    playlists,
    queue,
    account,
    youtube,
    soundcloud,
    spotify,
    spotifyAccount,
    soundcloudImport,
    youtubeImport,
    updates,
    tray,
    backups,
    logs,
    release,
    panels,
    mini,
    windowControls,
  } = stores;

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
  /** Whether the name to save the Queue under is being asked for. */
  let savingQueue = $state(false);
  let queueBeingSaved = $state(false);
  $effect(() => {
    if (!player.state?.current) untrack(closeNowPlaying);
  });
  // Once the first screen is there, the pages a click is likely to want are loaded in
  // the background. Only their code: nothing is mounted and no data is asked for.
  const firstScreen = $derived(
    store.navigation !== null &&
      (route?.view !== 'home' || catalog.home !== null || catalog.error !== null),
  );
  $effect(() => {
    if (!firstScreen || mini.on) return;
    return untrack(() =>
      preloadWhenIdle(
        [libraryPage, searchPage, playlistPage, discoverPage, nowPlayingView].map(
          (page) => () => page.preload(),
        ),
      ),
    );
  });
  /** Whether Rust has the window fullscreen; Now Playing turns the whole screen into its stage. */
  let fullscreen = $state(false);
  function setFullscreen(on: boolean) {
    // Rust answers with an event; a preview or a failure leaves the window as it was.
    void Promise.resolve()
      .then(() => tauriBridge.setWindowFullscreen(on))
      .catch(() => {});
  }
  /** Leaving for another page, by sidebar, top bar or history, ends Now Playing and fullscreen. */
  const closeNowPlaying = () => {
    nowPlayingOpen = false;
    sidebarShown = true;
    if (untrack(() => fullscreen)) setFullscreen(false);
  };
  /** Now Playing keeps the sidebar by default; this tucks it away and pulls it out again. */
  let sidebarShown = $state(true);
  const pageKey = $derived(
    route?.view === 'playlist' || route?.view === 'hit' ? `${route.view}/${route.id}` : route?.view,
  );
  const queueOpen = $derived(store.navigation?.queueOpen ?? false);
  /** The stores whose failures the banner shows. */
  const failable = failableStores(stores);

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
    saveQueue,
    removeEntry,
    offerLikeBack,
  } = createAppActions(() => player, () => playlists, () => store, () => library);
  untrack(() => library).onunliked = offerLikeBack;

  /** Where every service is connected; prompts elsewhere send the user here. */
  const openSettings = () => {
    closeNowPlaying();
    void store.navigate({ view: 'settings' });
  };

  /** The gear opens Settings, and pressed again goes back where the user was. */
  function toggleSettings() {
    if (route?.view !== 'settings') {
      openSettings();
      return;
    }
    // Now Playing sits over Settings: the press shows Settings itself.
    if (nowPlayingOpen) closeNowPlaying();
    else if (store.navigation?.canGoBack) void store.back();
    else void store.navigate({ view: 'home' });
  }

  /** How many songs each list of liked songs holds, for the library panel. */
  const liked = $derived({
    lumen: library.summary?.likedCount ?? 0,
    spotify: spotify.status?.imported ?? 0,
    soundcloud: soundcloudImport.status?.imported ?? 0,
    youtube: youtubeImport.status?.imported ?? 0,
  });

  /** Opens one tab of the Library page. */
  function showLibrary(part: LibraryPart) {
    closeNowPlaying();
    library.go(part);
    void store.navigate({ view: 'library' });
  }

  let searchbar = $state<TopBar>();
  /** Search and the page one of its hits opened are one visit. */
  const searching = $derived(route?.view === 'search' || route?.view === 'hit');

  // Any move to another page, the back and forward buttons included, ends Now Playing.
  $effect(() => {
    void pageKey;
    untrack(closeNowPlaying);
  });

  // The search field is on every page, so what a visit typed is dropped when it ends.
  $effect(() => {
    const view = route?.view;
    untrack(() => {
      if (view && !searching) catalog.forgetDraft();
    });
  });

  // Now Playing covers the page, so a half-typed search does not linger behind it.
  $effect(() => {
    if (nowPlayingOpen) untrack(() => catalog.forgetDraft());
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
      case 'undo':
        player.act();
        break;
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
    let stopFullscreen: (() => void) | undefined;
    let gone = false;
    /** An event that comes in while the state is being read is newer than the answer. */
    let heard = false;
    Promise.resolve()
      .then(() =>
        tauriBridge.onWindowFullscreenChanged((on) => {
          heard = true;
          fullscreen = on;
        }),
      )
      .then((stop) => (gone ? stop() : (stopFullscreen = stop)))
      // After subscribing, so a change in between is not lost: the window may already be
      // fullscreen when the page loads (a reload while fullscreen).
      .then(() => tauriBridge.isWindowFullscreen())
      .then((on) => {
        if (!gone && !heard) fullscreen = on;
      })
      .catch(() => {});
    const disconnect = connectAppStores(stores, updateReport);
    return () => {
      gone = true;
      stopFullscreen?.();
      disconnect();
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
    onnavigate={(next) => {
      closeNowPlaying();
      return store.navigate(next);
    }}
    oncreate={createAndOpen}
    {liked}
    artists={library.artists}
    onwantartists={() => void library.loadArtists()}
    onartist={(name) => {
      closeNowPlaying();
      catalog.typed = name;
      search();
    }}
    onliked={showLibrary}
    onhide={(playlistId) => void playlists.setHidden(playlistId, true)}
    onrename={(playlistId) => {
      closeNowPlaying();
      playlists.requested = { id: playlistId, action: 'rename' };
      store.navigate({ view: 'playlist', id: playlistId });
    }}
    ondelete={(playlistId) => playlists.askDelete(playlistId)}
  />
{/snippet}

{#snippet topBar()}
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
    onsettings={toggleSettings}
    privateSession={library.privateSession}
    onendprivate={() => void library.setPrivateSession(false)}
  />
{/snippet}

{#snippet mainView()}
  <MainFrame
    view={route?.view}
    {pageKey}
    entry={store.navigation?.entry}
    ahead={store.navigation?.canGoForward}
    covered={nowPlayingOpen}
  >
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

    {#if nowPlayingOpen}
      {@const NowPlayingView = nowPlayingView.current}
      {#if NowPlayingView}
        <NowPlayingView
          {player}
          {queue}
          {library}
          onclose={closeNowPlaying}
          {sidebarShown}
          ontogglesidebar={() => (sidebarShown = !sidebarShown)}
          {fullscreen}
          mini={mini.on}
          ontogglefullscreen={() => setFullscreen(!fullscreen)}
          onqueue={queueTrack}
          onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
        />
      {/if}
    {/if}

    <!-- Kept mounted behind Now Playing, so the page is as it was when it closes. -->
    <div class="route-slot" hidden={nowPlayingOpen}>
    {#if route?.view === 'home'}
      <Home
        {catalog}
        {library}
        {playlists}
        account={account.status}
        soundcloud={soundcloud.status}
        spotify={spotify.status}
        spotifyPlayback={spotifyAccount.status}
        playing={player.state?.current?.track.id ?? null}
        onsettings={openSettings}
        onopen={openPlaylist}
        onqueue={queueTrack}
        onshowall={showLibrary}
      />
    {:else if route?.view === 'discover'}
      {@const Discover = discoverPage.current}
      {#if Discover}
        <Discover {catalog} {library} onopen={openPlaylist} onqueue={queueTrack} />
      {/if}
    {:else if route?.view === 'search'}
      {@const Search = searchPage.current}
      {#if Search}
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
      {/if}
    {:else if route?.view === 'library'}
      {@const Library = libraryPage.current}
      {#if Library}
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
      {/if}
    {:else if route?.view === 'settings'}
      {@const Settings = settingsPage.current}
      {#if Settings}
        <Settings
          {account}
          {audioSettings}
          {youtube}
          {soundcloud}
          {spotify}
          {spotifyAccount}
          {updates}
          {tray}
          {backups}
          {logs}
          {about}
          {playlists}
          privateSession={library.privateSession}
          onprivatesession={(enabled) => library.setPrivateSession(enabled)}
        />
      {/if}
    {:else if route?.view === 'playlist'}
      {@const id = route.id}
      {@const Playlist = playlistPage.current}
      {#if Playlist}
        <Playlist
          {playlists}
          {library}
          {id}
          matched={spotify.matching?.matched ?? 0}
          spotify={spotify.status}
          shuffle={player.state?.shuffle ?? false}
          onshuffle={() => void player.toggleShuffle()}
          onqueue={queueTrack}
          onsay={(message) => player.say(message)}
          onremove={removeEntry}
        />
      {/if}
    {:else if route?.view === 'hit'}
      {@const id = route.id}
      {@const HitPage = hitPage.current}
      {#if HitPage}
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
    {/if}
    </div>
  </MainFrame>
{/snippet}

{#snippet queuePanel()}
  {@const QueuePanel = queuePanelView.current}
  {#if QueuePanel}
    <QueuePanel
      {player}
      {queue}
      onclose={() => void store.toggleQueue()}
      onsave={() => {
        // An older failure is not this dialog's to show.
        playlists.error = null;
        savingQueue = true;
      }}
    />
  {/if}
{/snippet}

{#snippet playerBar()}
  <PlayerBar
    {player}
    {library}
    {audioSettings}
    {queueOpen}
    {nowPlayingOpen}
    ontogglequeue={() => void store.toggleQueue()}
    ontogglenowplaying={player.state?.current
      ? () => (nowPlayingOpen ? closeNowPlaying() : (nowPlayingOpen = true))
      : undefined}
  />
{/snippet}

<!-- The mini player is the whole window; Rust has shrunk it. -->
{#if mini.on}
  {@const MiniPlayer = miniPlayerView.current}
  {#if MiniPlayer}
    <MiniPlayer {player} {mini} />
  {/if}
{:else}
  <AppShell
    {panels}
    topbar={topBar}
    left={sidebar}
    main={mainView}
    right={queueOpen ? queuePanel : undefined}
    leftHidden={nowPlayingOpen && !sidebarShown}
    immersive={nowPlayingOpen && fullscreen}
    player={playerBar}
  />

  {#if playlists.picking}
    {@const PlaylistPicker = playlistPicker.current}
    {#if PlaylistPicker}
      <PlaylistPicker
        title={playlists.picking.title}
        playlists={playlists.playlists}
        onchoose={(playlistId) => void addTo(playlistId)}
        oncreate={(name) => void createAndAdd(name)}
        onclose={() => playlists.stopChoosing()}
      />
    {/if}
  {/if}

  {#if savingQueue}
    {@const PlaylistPicker = playlistPicker.current}
    {#if PlaylistPicker}
      <PlaylistPicker
        error={playlists.error}
        busy={queueBeingSaved}
        oncreate={async (name) => {
          queueBeingSaved = true;
          if (await saveQueue(name)) savingQueue = false;
          queueBeingSaved = false;
        }}
        onclose={() => (savingQueue = false)}
      />
    {/if}
  {/if}

  {#if playlists.deleting}
    {@const doomed = playlists.find(playlists.deleting)}
    {#if doomed}
      <DeletePlaylistDialog
        playlist={doomed}
        error={playlists.error}
        busy={playlists.removing}
        onconfirm={() => void playlists.confirmDelete()}
        oncancel={() => playlists.cancelDelete()}
      />
    {/if}
  {/if}

  {#if !(nowPlayingOpen && fullscreen)}
    <WindowControls controls={windowControls} />
  {/if}
{/if}

<!-- A new notice is a new element, so it is announced again. The mini player shows it too. -->
{#key player.notice}
  {#if player.notice}
    <Toast
      message={player.notice.message}
      info={player.notice.from === 'info'}
      action={player.notice.action && { label: player.notice.action.label, run: () => player.act() }}
      onhold={(held) => player.hold(held)}
      ondismiss={() => player.dismissNotice()}
    />
  {/if}
{/key}
