<!-- The page behind a playlist route: a local playlist and its songs. -->
<script lang="ts">
  import { SOURCE_NAMES } from '../lib/sources';
  import MusicNotesIcon from 'phosphor-svelte/lib/MusicNotesIcon';
  import DotsThreeIcon from 'phosphor-svelte/lib/DotsThreeIcon';
  import PencilSimpleIcon from 'phosphor-svelte/lib/PencilSimpleIcon';
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import ShuffleIcon from 'phosphor-svelte/lib/ShuffleIcon';
  import TrashIcon from 'phosphor-svelte/lib/TrashIcon';
  import { tick, untrack } from 'svelte';
  import { placeholderArt } from '../lib/art';
  import CoverArt from '../lib/components/CoverArt.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import TrackTable from '../lib/components/TrackTable.svelte';
  import Button from '../lib/components/ui/Button.svelte';
  import ContextMenu from '../lib/components/ui/ContextMenu.svelte';
  import IconButton from '../lib/components/ui/IconButton.svelte';
  import { MenuState, type MenuItem } from '../lib/components/ui/menu.svelte';
  import Tooltip from '../lib/components/ui/Tooltip.svelte';
  import { countLabel, formatTotalDuration } from '../lib/format';
  import { usePageTint } from '../lib/pageTint.svelte';
  import type { LibraryStore } from '../lib/stores/library.svelte';
  import type { QueuePlacement, SourceKind } from '../lib/ipc';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
  import { HeaderTint } from '../lib/stores/headerTint.svelte';
  import { successiveWindows } from '../lib/stores/trackWindow.svelte';

  interface Props {
    playlists: PlaylistsStore;
    library: LibraryStore;
    id: string;
    /** How many imported songs have a match. */
    matched: number;
    /** Whether the Queue is shuffled, as Rust says. */
    shuffle: boolean;
    onshuffle: () => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
  }

  let { playlists, library, id, matched, shuffle, onshuffle, onqueue }: Props = $props();

  const playlist = $derived(playlists.find(id));
  const headerTint = new HeaderTint((trackId) => library.artworkColor(trackId));
  const tint = $derived(headerTint.of(playlist?.coverTrack ?? null));
  usePageTint(() => (playlist ? { tone: placeholderArt(playlist.name).tone, ...tint } : null));
  const nextTracks = successiveWindows();
  /** A new window whenever the playlist's name or entries change. */
  const tracks = $derived.by(() => {
    void playlists.version(id);
    // Another playlist keeps nothing of this one's rows.
    return nextTracks(
      (total) =>
        playlists.windowOf(id, total, (held) => void library.watch(held.map((row) => row.id))),
      id,
    );
  });
  /** Where "play" starts: the first song, once its page is here. */
  const first = $derived(tracks.row(0));

  function play(position: number, source?: SourceKind) {
    const row = tracks.row(position);
    if (row) void library.play({ kind: 'playlist', id }, position, row.id, source);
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
  let confirming = $state(false);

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

  const menu = new MenuState();

  /** An imported playlist is its service's: here it can only be deleted. */
  function openMenu(event: MouseEvent) {
    if (!playlist) return;
    const items: MenuItem[] = [
      ...(playlist.importedFrom
        ? []
        : [{ label: 'Rename', Icon: PencilSimpleIcon, onselect: () => void startRenaming() }]),
      { label: 'Delete playlist', Icon: TrashIcon, onselect: () => (confirming = true) },
    ];
    menu.show(event, playlist.name, items);
  }
</script>

{#if playlist}
  <div class="page">
    <!-- The backdrop takes the dominant colour of the cover. -->
    <header
      class="hero"
      data-tone={placeholderArt(playlist.name).tone}
      style:--glow={tint?.glow}
      style:--ground={tint?.ground}
    >
      <div class="cover">
        <CoverArt
          title={playlist.name}
          trackId={playlist.coverTrack}
          size={300}
          onpicture={(trackId) => void headerTint.pictureLoaded(trackId)}
        />
      </div>
      <div class="min-w-0 flex-1">
        <p class="hero-label">
          {playlist.importedFrom
            ? `Playlist from ${SOURCE_NAMES[playlist.importedFrom]}`
            : 'Playlist'}
        </p>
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
        <p class="hero-meta text-ink-soft mt-3 flex flex-wrap items-center gap-x-2 gap-y-1 tabular-nums">
          <span class="whitespace-nowrap">
            {countLabel(playlist.trackCount, 'track', 'tracks')}
          </span>
          {#if playlist.trackCount > 0 && playlist.durationMs > 0}
            <span aria-hidden="true">·</span>
            <span class="whitespace-nowrap">
              {playlist.withoutLength > 0 ? 'at least ' : ''}{formatTotalDuration(playlist.durationMs)}
            </span>
          {/if}
        </p>
      </div>
    </header>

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
      {#if confirming}
        <div class="flex flex-wrap items-center gap-2">
          <span class="text-ink-soft">Delete this playlist?</span>
          <Button
            aria-label="Delete the playlist {playlist.name}"
            onclick={() => void playlists.remove(id)}
          >
            Delete it
          </Button>
          <!-- Takes the keyboard, so Enter keeps the playlist. -->
          <Button
            variant="ghost"
            onclick={() => (confirming = false)}
            {@attach (button: HTMLElement) => button.focus()}
          >
            Keep it
          </Button>
        </div>
      {/if}
    </div>
    {#if menu.open}
      <ContextMenu {...menu.open} onclose={() => menu.close()} />
    {/if}

    {#if playlist.trackCount === 0 && playlist.importedFrom}
      <EmptyState Icon={MusicNotesIcon} title="No songs here">
        It had no songs Lumen can import. Change it on {SOURCE_NAMES[playlist.importedFrom]} and import again.
      </EmptyState>
    {:else if playlist.trackCount === 0}
      <EmptyState Icon={MusicNotesIcon} title="No songs here yet">
        Press the plus on a song in the search results or your library to put it in this playlist.
      </EmptyState>
    {:else}
      <section aria-labelledby="playlist-tracks">
        <h2 id="playlist-tracks" class="sr-only">Songs</h2>
        <TrackTable
          {tracks}
          labelledby="playlist-tracks"
          dated={!playlist.importedFrom}
          onplay={play}
          liked={(trackId) => library.isLiked(trackId)}
          onlike={(trackId) => void library.toggle(trackId)}
          {onqueue}
          onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
          onremove={playlist.importedFrom
            ? undefined
            : (position, row) => void playlists.removeEntry(id, position, row.id)}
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
