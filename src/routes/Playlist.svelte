<!-- The page behind a playlist route: a local playlist and its songs. -->
<script lang="ts">
  import { SOURCE_NAMES } from '../lib/sources';
  import MusicNotesIcon from '../lib/icons/MusicNotesIcon.svelte';
  import ArrowsClockwiseIcon from '../lib/icons/ArrowsClockwiseIcon.svelte';
  import ChromeIcon from '../lib/components/ui/ChromeIcon.svelte';
  import DotsThreeIcon from '../lib/icons/DotsThreeIcon.svelte';
  import EyeSlashIcon from '../lib/icons/EyeSlashIcon.svelte';
  import PencilSimpleIcon from '../lib/icons/PencilSimpleIcon.svelte';
  import PlayIcon from '../lib/icons/PlayIcon.svelte';
  import ShuffleIcon from '../lib/icons/ShuffleIcon.svelte';
  import TrashIcon from '../lib/icons/TrashIcon.svelte';
  import { tick, untrack } from 'svelte';
  import { placeholderArt } from '../lib/art';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import TrackTable from '../lib/components/TrackTable.svelte';
  import Button from '../lib/components/ui/Button.svelte';
  import ContextMenu from '../lib/components/ui/ContextMenu.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import { MenuState, type MenuItem } from '../lib/components/ui/menu.svelte';
  import PageHero from '../lib/components/ui/PageHero.svelte';
  import Tooltip from '../lib/components/ui/Tooltip.svelte';
  import { countLabel, formatTotalDuration } from '../lib/format';
  import { updateWait } from '../lib/libraryUpdate';
  import { usePageTint } from '../lib/pageTint.svelte';
  import type { LibraryStore } from '../lib/stores/library.svelte';
  import type { QueuePlacement, SourceKind, SpotifyImport, TrackRow } from '../lib/ipc';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import { HeaderTint } from '../lib/stores/headerTint.svelte';
  import { ListFind } from '../lib/stores/listFind.svelte';
  import { successiveWindows } from '../lib/stores/trackWindow.svelte';

  interface Props {
    playlists: PlaylistsStore;
    library: LibraryStore;
    id: string;
    /** How many imported songs have a match. */
    matched: number;
    /** Where the Spotify import and its updates stand, as Rust says. */
    spotify: SpotifyImport | null;
    /** Whether the Queue is shuffled, as Rust says. */
    shuffle: boolean;
    onshuffle: () => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Tells the user something short, as a notice over the app. */
    onsay: (message: string) => void;
    /** Takes the entry out and offers to put it back. */
    onremove: (id: string, position: number, row: TrackRow) => void;
  }

  let { playlists, library, id, matched, spotify, shuffle, onshuffle, onqueue, onsay, onremove }: Props = $props();

  const playlist = $derived(playlists.find(id));
  const headerTint = new HeaderTint((trackId) => library.artworkColor(trackId));
  const tint = $derived(headerTint.of(playlist?.coverTrack ?? null));
  usePageTint(() => (playlist ? { tone: placeholderArt(playlist.name).tone, ...tint } : null));
  const learn = (held: TrackRow[]) => void library.watch(held.map((row) => row.id));
  const nextTracks = successiveWindows();
  /** A new window whenever the playlist's name or entries change. */
  const tracks = $derived.by(() => {
    void playlists.version(id);
    // Another playlist keeps nothing of this one's rows.
    return nextTracks(
      (total) => playlists.windowOf(id, total, learn),
      id,
    );
  });
  /** Where "play" starts: the first song, once its page is here. */
  const first = $derived(tracks.row(0));

  function play(position: number, source?: SourceKind, row = tracks.row(position)) {
    if (row) void library.play({ kind: 'playlist', id }, position, row.id, source);
  }

  /** From this many songs on there is a filter box: fewer are seen at a glance. */
  const FILTER_FROM = 8;
  /** How long the typing rests before the number of matches is read out. */
  const SAY_AFTER_MS = 800;

  let typed = $state('');
  // Nothing is searched for once the playlist is gone: the page stays a moment
  // longer, until it is told to leave.
  const wanted = $derived(playlist ? typed.trim() : '');
  const finder = new ListFind();
  const found = $derived(wanted && finder.found?.list === id ? finder.found : null);

  // The box starts empty on another playlist.
  $effect.pre(() => {
    void id;
    untrack(() => (typed = ''));
  });
  // Asked again when the list changes, so what is shown follows it.
  $effect(() => {
    const [list, text] = [id, wanted];
    void playlists.version(list);
    void matched;
    untrack(() => finder.ask(list, text, playlists.findIn(list, text, learn)));
  });
  // The table shows the matches, so the first song is asked for here: the play
  // button still starts the whole playlist.
  $effect(() => {
    if (found) tracks.show(0, 1);
  });

  const hits = $derived(found ? countLabel(found.tracks.total ?? 0, 'match', 'matches') : '');
  let spoken = $state('');
  $effect(() => {
    void wanted;
    const words = hits;
    spoken = '';
    if (!words) return;
    const timer = setTimeout(() => (spoken = words), SAY_AFTER_MS);
    return () => clearTimeout(timer);
  });

  /** A box in use stays, however short the list gets: taking it drops the focus. */
  let boxFocused = $state(false);

  function clearOnEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !typed) return;
    event.preventDefault();
    typed = '';
  }

  // A song that has been matched can be played, so the rows in view are asked
  // for again. They stay until the answers come.
  let shown: number | null = null;
  $effect(() => {
    const now = matched;
    untrack(() => {
      if (shown !== null && now !== shown) tracks.refresh();
      shown = now;
    });
  });

  let renaming = $state(false);
  let name = $state('');
  let box = $state<HTMLInputElement>();

  async function startRenaming() {
    name = playlist?.name ?? '';
    renaming = true;
    await tick();
    box?.select();
  }

  function finishRenaming(event: SubmitEvent) {
    event.preventDefault();
    if (name.trim()) void playlists.rename(id, name);
    renaming = false;
  }

  // Rust says of a pull what it says of any update: one that waits holds up
  // every pull of that service, whichever page asked for it.
  const wait = $derived(
    playlist?.importedFrom === 'spotify' && spotify?.update && spotify.state === 'coolingDown'
      ? `${SOURCE_NAMES.spotify}: ${updateWait(spotify.untilMs)}`
      : '',
  );

  let pulling = $state(false);

  /** Reads the playlist at its service and adds what is new; nothing is taken out. */
  async function pull() {
    if (pulling) return;
    pulling = true;
    try {
      const result = await playlists.pull(id);
      if (result === null) return;
      if (result.signingIn) {
        onsay('Sign in to Spotify in the window that opened; the new songs are added after');
      } else {
        onsay(
          result.added === 0
            ? 'Already up to date'
            : `Added ${countLabel(result.added, 'new song', 'new songs')}`,
        );
      }
    } finally {
      pulling = false;
    }
  }

  const menu = new MenuState();

  /** Every playlist is the user's to rename or hide; only their own can be deleted. */
  function openMenu(event: MouseEvent) {
    if (!playlist) return;
    const items: MenuItem[] = [
      { label: 'Rename', Icon: PencilSimpleIcon, onselect: () => void startRenaming() },
      { label: 'Hide playlist', Icon: EyeSlashIcon, onselect: () => void playlists.setHidden(id, true) },
    ];
    // An imported playlist is hidden, never deleted.
    if (!playlist.importedFrom) {
      items.push({
        label: 'Delete playlist',
        Icon: TrashIcon,
        onselect: () => playlists.askDelete(id),
      });
    }
    menu.show(event, playlist.name, items);
  }

  // The sidebar menu asks for Rename before it opens this page.
  $effect(() => {
    const request = playlists.requested;
    if (!request || request.id !== id || !playlist) return;
    playlists.requested = null;
    void startRenaming();
  });
</script>

{#if playlist}
  <div class="page">
    <PageHero
      label={playlist.importedFrom
        ? `Playlist from ${SOURCE_NAMES[playlist.importedFrom]}`
        : 'Playlist'}
      title={playlist.name}
      coverTrack={playlist.coverTrack}
      {tint}
      onpicture={(trackId) => void headerTint.pictureLoaded(trackId)}
    >
      {#snippet heading()}
        {#if renaming}
          <form class="mt-3 flex flex-wrap gap-2" onsubmit={finishRenaming}>
            <input
              bind:this={box}
              bind:value={name}
              class="picker-name"
              type="text"
              name="playlist-name"
              aria-label="Playlist name"
              autocomplete="off"
              spellcheck="false"
              onkeydown={(event) => event.key === 'Escape' && (renaming = false)}
            />
            <Button type="submit" variant="primary" disabled={!name.trim()}>Save</Button>
            <Button variant="ghost" onclick={() => (renaming = false)}>Cancel</Button>
          </form>
        {:else}
          <h1
            class="page-title playlist-title"
            data-long={playlist.name.length > 22 || undefined}
            title={playlist.name}
          >
            {playlist.name}
          </h1>
        {/if}
      {/snippet}
      {#snippet meta()}
        <span class="whitespace-nowrap">
          {countLabel(playlist.trackCount, 'song', 'songs')}
        </span>
        {#if playlist.trackCount > 0 && playlist.durationMs > 0}
          <span aria-hidden="true">·</span>
          <span class="whitespace-nowrap">
            {playlist.withoutLength > 0 ? 'at least ' : ''}{formatTotalDuration(playlist.durationMs)}
          </span>
        {/if}
      {/snippet}
    </PageHero>

    <div class="hero-actions">
      {#if playlist.trackCount > 0}
        <Tooltip label="Play">
          <IconButton
            label="Play {playlist.name}"
            variant="accent"
            size="lg"
            class="hero-play"
            aria-disabled={!first}
            onclick={() => play(0)}
          >
            <PlayIcon size={24} weight="fill" aria-hidden="true" />
          </IconButton>
        </Tooltip>
        <Tooltip label={shuffle ? 'Turn shuffle off' : 'Turn shuffle on'}>
          <IconButton label="Shuffle" size="lg" aria-pressed={shuffle} onclick={onshuffle}>
            <ShuffleIcon size={28} aria-hidden="true" />
          </IconButton>
        </Tooltip>
      {/if}
      {#if playlist.importedFrom}
        <Tooltip label="Add songs {SOURCE_NAMES[playlist.importedFrom]} has added since">
          <Button variant="ghost" disabled={pulling} onclick={() => void pull()}>
            <ArrowsClockwiseIcon size={18} aria-hidden="true" />
            {pulling ? 'Pulling…' : 'Pull new songs'}
          </Button>
        </Tooltip>
      {/if}
      <Tooltip label="More">
        <IconButton
          label="More options for {playlist.name}"
          size="lg"
          aria-haspopup="menu"
          onclick={openMenu}
        >
          <DotsThreeIcon size={32} weight="bold" aria-hidden="true" />
        </IconButton>
      </Tooltip>
      {#if playlist.trackCount >= FILTER_FROM || typed || boxFocused}
        <div class="find">
          {#if hits}<span class="text-ink-faint text-meta" aria-hidden="true">{hits}</span>{/if}
          <ChromeIcon name="searchSmall" />
          <input
            bind:value={typed}
            class="library-search find-box"
            type="search"
            name="playlist-search"
            aria-label="Search in this playlist"
            placeholder="Title, artist or album…"
            autocomplete="off"
            spellcheck="false"
            onkeydown={clearOnEscape}
            onfocus={() => (boxFocused = true)}
            onblur={() => (boxFocused = false)}
          />
          <p class="sr-only" role="status" data-testid="found-spoken">{spoken}</p>
        </div>
      {/if}
    </div>
    {#if playlist.importedFrom === 'spotify'}
      <!-- Always here, so a screen reader reads the words once, when they come. -->
      <p class={wait ? 'mb-4' : 'sr-only'} role="status">{wait}</p>
    {/if}
    {#if menu.open}
      <ContextMenu {...menu.open} onclose={() => menu.close()} />
    {/if}

    {#if playlist.trackCount === 0 && playlist.importedFrom}
      <EmptyState Icon={MusicNotesIcon} title="No songs here">
        It had no songs Lumen can import. Press the plus on a song in the search results or your
        library to put one here.
      </EmptyState>
    {:else if playlist.trackCount === 0}
      <EmptyState Icon={MusicNotesIcon} title="No songs here yet">
        Press the plus on a song in the search results or your library to put it in this playlist.
      </EmptyState>
    {:else if found && found.tracks.total === 0}
      <EmptyState Icon={MusicNotesIcon} title="Nothing matches">
        No song here has “{found.text}” in its title, artist or album. Press Escape in the search box
        to see every song.
      </EmptyState>
    {:else}
      <section aria-labelledby="playlist-tracks">
        <h2 id="playlist-tracks" class="sr-only">Songs</h2>
        <TrackTable
          tracks={found?.tracks ?? tracks}
          filtered={found !== null}
          labelledby="playlist-tracks"
          onplay={play}
          liked={(trackId) => library.isLiked(trackId)}
          onlike={(trackId) => void library.toggle(trackId)}
          {onqueue}
          onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
          onremove={(position, row) => void onremove(id, position, row)}
          onmove={wanted
            ? undefined
            : (position, row, to) => void playlists.moveEntry(id, position, to, row.id)}
        />
      </section>
    {/if}
  </div>
{:else if playlists.playlists}
  <div class="page">
    <EmptyState Icon={MusicNotesIcon} title="This playlist is gone">
      It was deleted. Pick another one from the sidebar.
    </EmptyState>
  </div>
{/if}

<style>
  /* At the far end of the actions; on a line of its own where they wrap. */
  .find {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-inline-start: auto;
    color: var(--color-ink-faint);
  }

  .find-box {
    flex: none;
    width: 220px;
    height: 32px;
  }

  /* Subtle pill on hover for the round hero buttons (not the accent play button). */
  .hero-actions :global(.icon-btn:not(.icon-btn-accent)) {
    transition: background-color 120ms ease, color 120ms ease;
  }

  .hero-actions :global(.icon-btn:not(.icon-btn-accent):hover),
  .hero-actions :global(.icon-btn[aria-pressed='true']) {
    background: color-mix(in oklab, var(--color-ink) 10%, transparent);
    color: var(--color-ink);
  }
</style>
