<!-- The page behind a search hit: the songs of an album, an artist or a playlist. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import ArrowLeftIcon from 'phosphor-svelte/lib/ArrowLeftIcon';
  import MusicNotesIcon from 'phosphor-svelte/lib/MusicNotesIcon';
  import { placeholderArt } from '../lib/art';
  import CoverArt from '../lib/components/CoverArt.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import TrackList from '../lib/components/TrackList.svelte';
  import { countLabel, hitLabel } from '../lib/format';
  import { usePageTint } from '../lib/pageTint.svelte';
  import type { QueuePlacement } from '../lib/ipc';
  import type { CatalogStore } from '../lib/stores/catalog.svelte';
  import type { LibraryStore } from '../lib/stores/library.svelte';
  import { HeaderTint } from '../lib/stores/headerTint.svelte';
  import type { PlaylistsStore } from '../lib/stores/playlists.svelte';

  interface Props {
    catalog: CatalogStore;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** The hit whose page this is. */
    id: string;
    onplay: (trackId: string) => void;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    onback: () => void;
    /** Opens Settings, where the accounts are. */
    onsettings: () => void;
  }

  let { catalog, library, playlists, id, onplay, onqueue, onback, onsettings }: Props = $props();

  /** Only the page of this hit counts; an older one's answer may still be on its way. */
  const page = $derived(catalog.hitPage?.hit.id === id ? catalog.hitPage : null);

  // Rust holds what it asked the service; asking again for a held page sends nothing.
  $effect(() => {
    const opened = id;
    untrack(() => void catalog.loadHitPage(opened));
  });

  // Asks Rust which of the songs on show are liked.
  $effect(() => {
    if (page) void library.watch(page.tracks.map((track) => track.id));
  });

  /** Albums and playlists are headed under their cover's colour; artists are not. */
  const lit = $derived(page !== null && page.hit.kind !== 'artist');
  const cover = $derived(page?.hit.hasArt ? page.hit.id : null);
  const headerTint = new HeaderTint((trackId) => library.artworkColor(trackId));
  const tint = $derived(lit ? headerTint.of(cover) : null);
  usePageTint(() => (page && lit ? { tone: placeholderArt(page.hit.title).tone, ...tint } : null));

  const line = $derived(
    page ? [...page.hit.by, page.hit.detail].filter(Boolean).join(' · ') : '',
  );
</script>

<div class="page">
  <button type="button" class="chip" onclick={onback}>
    <ArrowLeftIcon size={16} aria-hidden="true" />
    <span class="ml-2">Back to search</span>
  </button>

  {#if page}
    <header
      class={lit ? 'hero mt-2' : 'mt-6 flex items-center gap-6'}
      data-tone={lit ? placeholderArt(page.hit.title).tone : undefined}
      style:--glow={tint?.glow}
      style:--ground={tint?.ground}
    >
      <div class={lit ? 'cover' : 'size-32 shrink-0 [&_.art]:rounded-full'}>
        <CoverArt
          title={page.hit.title}
          trackId={cover}
          size={300}
          onpicture={lit ? (trackId) => void headerTint.pictureLoaded(trackId) : undefined}
        />
      </div>
      <div class="min-w-0">
        <h1 class="page-title truncate" title={page.hit.title}>{page.hit.title}</h1>
        <p class="text-ink-soft mt-3 truncate tabular-nums">
          <span class="font-semibold">{hitLabel(page.hit.kind)}</span>
          {#if line}<span aria-hidden="true"> · </span>{line}{/if}
          {#if page.status === 'ready'}
            <span aria-hidden="true"> · </span>{countLabel(page.tracks.length, 'song', 'songs')}
          {/if}
        </p>
      </div>
    </header>
  {/if}

  <div aria-live="polite">
    {#if !page || page.status === 'loading'}
      <EmptyState Icon={MusicNotesIcon} title="Loading the songs…">This takes a moment.</EmptyState>
    {:else if page.status === 'empty'}
      <EmptyState Icon={MusicNotesIcon} title="No songs here">
        YouTube Music lists no songs on this page.
      </EmptyState>
    {:else if page.status === 'offline'}
      <EmptyState Icon={MusicNotesIcon} title="Could not reach YouTube Music">
        Check your internet connection.
        <br />
        <button type="button" class="chip mt-4" onclick={() => void catalog.loadHitPage(id, true)}>
          Try again
        </button>
      </EmptyState>
    {:else if page.status === 'unexpected'}
      <EmptyState Icon={MusicNotesIcon} title="YouTube Music gave an unexpected answer">
        Three in a row pause YouTube Music.
        <br />
        <button type="button" class="chip mt-4" onclick={() => void catalog.loadHitPage(id, true)}>
          Try again
        </button>
      </EmptyState>
    {:else if page.status === 'blocked'}
      <EmptyState Icon={MusicNotesIcon} title="YouTube Music is not asked right now">
        Settings says why.
        <br />
        <button type="button" class="chip mt-4" onclick={onsettings}>Open Settings</button>
        <button type="button" class="chip mt-4" onclick={() => void catalog.loadHitPage(id, true)}>
          Try again
        </button>
      </EmptyState>
    {/if}
  </div>

  {#if page?.status === 'ready'}
    <section class="mt-8" aria-labelledby="hit-songs">
      <h2 id="hit-songs" class="sr-only">Songs</h2>
      <TrackList
        tracks={page.tracks}
        labelledby="hit-songs"
        {onplay}
        {onqueue}
        liked={(trackId) => library.isLiked(trackId)}
        onlike={(trackId) => void library.toggle(trackId)}
        onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
      />
    </section>
  {/if}
</div>
