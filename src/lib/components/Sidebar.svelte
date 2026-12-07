<script lang="ts">
  import BooksIcon from 'phosphor-svelte/lib/BooksIcon';
  import HouseIcon from 'phosphor-svelte/lib/HouseIcon';
  import PlusIcon from 'phosphor-svelte/lib/PlusIcon';
  import { tick } from 'svelte';
  import { countLabel } from '../format';
  import type { PlaylistSummary, Route } from '../ipc';
  import { SOURCE_NAMES } from '../sources';
  import BrandMark from './BrandMark.svelte';
  import VirtualRows from './VirtualRows.svelte';

  interface Props {
    /** `null` until Rust has said. */
    playlists: PlaylistSummary[] | null;
    route: Route | undefined;
    onnavigate: (route: Route) => void;
    /** Makes a playlist with this name and opens it. */
    oncreate: (name: string) => void;
  }

  let { playlists, route, onnavigate, oncreate }: Props = $props();

  const destinations = [
    { view: 'home', label: 'Home', Icon: HouseIcon },
    { view: 'library', label: 'Library', Icon: BooksIcon },
  ] as const;

  const activePlaylistIndex = $derived.by(() => {
    if (route?.view !== 'playlist' || !playlists) return undefined;
    const index = playlists.findIndex((playlist) => playlist.id === route.id);
    return index >= 0 ? index : undefined;
  });

  let naming = $state(false);
  let name = $state('');
  let box = $state<HTMLInputElement>();
  let playlistNav = $state<HTMLDivElement>();
  let createButton = $state<HTMLButtonElement>();

  async function startNaming() {
    naming = true;
    await tick();
    box?.focus();
  }

  async function finishNaming(event: SubmitEvent) {
    event.preventDefault();
    if (!name.trim()) return;
    oncreate(name);
    name = '';
    naming = false;
    await tick();
    const currentPlaylistLink = playlistNav?.querySelector<HTMLAnchorElement>('a[aria-current="page"]');
    (currentPlaylistLink ?? createButton)?.focus();
  }

  function cancelNaming() {
    name = '';
    naming = false;
  }

  /** Rust owns the route, so the link never changes the page by itself. */
  function open(event: MouseEvent, next: Route) {
    event.preventDefault();
    onnavigate(next);
  }
</script>

<nav class="sidebar scroller" aria-label="Main">
  <div class="brand">
    <BrandMark />
  </div>

  <ul class="flex flex-col gap-1">
    {#each destinations as { view, label, Icon }, order (view)}
      {@const current = route?.view === view}
      <li class="rise" style:--order={order}>
        <a
          class="nav-link h-11 gap-3 text-[15px] font-semibold"
          href="#{view}"
          draggable="false"
          aria-current={current ? 'page' : undefined}
          onclick={(event) => open(event, { view })}
        >
          <Icon size={22} weight={current ? 'fill' : 'regular'} aria-hidden="true" />
          {label}
        </a>
      </li>
    {/each}
  </ul>

  <div class="sidebar-rule"></div>
  <h2 id="playlists-title" class="sr-only">Playlists</h2>
  {#if naming}
    <form class="mb-3 shrink-0 px-1 py-0.5" onsubmit={finishNaming}>
      <input
        bind:this={box}
        bind:value={name}
        class="picker-name w-full"
        type="text"
        name="new-playlist"
        aria-label="Name of the new playlist"
        placeholder="Name, then Enter"
        autocomplete="off"
        spellcheck="false"
        onkeydown={(event) => event.key === 'Escape' && cancelNaming()}
        onblur={() => !name.trim() && cancelNaming()}
      />
    </form>
  {:else}
    <button bind:this={createButton} type="button" class="new-playlist" onclick={startNaming}>
      <PlusIcon size={16} weight="bold" aria-hidden="true" />
      New playlist
    </button>
  {/if}
  <div bind:this={playlistNav} class="scroller playlist-nav" data-scroller>
    {#if playlists?.length}
      <VirtualRows
        items={playlists}
        rowHeight={52}
        scrollToIndex={activePlaylistIndex}
        labelledby="playlists-title"
        key={(playlist) => playlist.id}
        class="playlist-nav-rows"
        rowClass="playlist-nav-row"
      >
        {#snippet row(playlist)}
          <a
            class="nav-link h-13 flex-col !items-stretch justify-center"
            href="#playlist/{playlist.id}"
            draggable="false"
            title={playlist.name}
            aria-label="{playlist.name}, playlist{playlist.importedFrom
              ? ` from ${SOURCE_NAMES[playlist.importedFrom]}`
              : ''}"
            aria-current={route?.view === 'playlist' && route.id === playlist.id ? 'page' : undefined}
            onclick={(event) => open(event, { view: 'playlist', id: playlist.id })}
          >
            <span class="text-ink truncate font-semibold">{playlist.name}</span>
            <span class="text-ink-faint truncate text-[13px]">
              {playlist.importedFrom ? `${SOURCE_NAMES[playlist.importedFrom]} · ` : ''}{countLabel(
                playlist.trackCount,
                'track',
                'tracks',
              )}
            </span>
          </a>
        {/snippet}
      </VirtualRows>
    {:else if playlists}
      <p class="text-ink-faint px-3 py-2">No playlists yet</p>
    {/if}
  </div>
</nav>
