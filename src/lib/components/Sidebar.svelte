<script lang="ts">
  import BooksIcon from 'phosphor-svelte/lib/BooksIcon';
  import GearSixIcon from 'phosphor-svelte/lib/GearSixIcon';
  import HouseIcon from 'phosphor-svelte/lib/HouseIcon';
  import MagnifyingGlassIcon from 'phosphor-svelte/lib/MagnifyingGlassIcon';
  import PlusIcon from 'phosphor-svelte/lib/PlusIcon';
  import { tick } from 'svelte';
  import type {
    AccountStatus,
    PlaylistSummary,
    Route,
    ServiceStatus,
    SoundcloudStatus,
    SpotifyPlayback,
  } from '../ipc';
  import AccountControl from './AccountControl.svelte';
  import BrandMark from './BrandMark.svelte';
  import SoundcloudControl from './SoundcloudControl.svelte';
  import SpotifyPlaybackControl from './SpotifyPlaybackControl.svelte';
  import { SOURCE_BADGES, SOURCE_NAMES } from '../sources';
  import SourceBadge from './SourceBadge.svelte';
  import VirtualRows from './VirtualRows.svelte';

  interface Props {
    /** `null` until Rust has said. */
    playlists: PlaylistSummary[] | null;
    route: Route | undefined;
    onnavigate: (route: Route) => void;
    /** Makes a playlist with this name and opens it. */
    oncreate: (name: string) => void;
    /** `null` until Rust has said. */
    account: AccountStatus | null;
    /** `null` until Rust has said. */
    youtube: ServiceStatus | null;
    onsignin: () => void;
    ondisconnect: () => void;
    onresume: () => void;
    /** `null` until Rust has said. */
    soundcloud: SoundcloudStatus | null;
    onsoundcloudlogin: () => void;
    onsoundclouddisconnect: () => void;
    onsoundcloudcheck: () => void;
    onsoundcloudresume: () => void;
    /** `null` until Rust has said. */
    spotifyPlayback: SpotifyPlayback | null;
    onplaybackconnect: () => void;
    onplaybackdisconnect: () => void;
  }

  let {
    playlists,
    route,
    onnavigate,
    oncreate,
    account,
    youtube,
    onsignin,
    ondisconnect,
    onresume,
    soundcloud,
    onsoundcloudlogin,
    onsoundclouddisconnect,
    onsoundcloudcheck,
    onsoundcloudresume,
    spotifyPlayback,
    onplaybackconnect,
    onplaybackdisconnect,
  }: Props = $props();

  const destinations = [
    { view: 'home', label: 'Home', Icon: HouseIcon },
    { view: 'search', label: 'Search', Icon: MagnifyingGlassIcon },
    { view: 'library', label: 'Library', Icon: BooksIcon },
    { view: 'settings', label: 'Settings', Icon: GearSixIcon },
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

<nav class="sidebar surface scroller" aria-label="Main">
  <div class="brand">
    <BrandMark />
  </div>

  <ul class="flex flex-col gap-1">
    {#each destinations as { view, label, Icon }, order (view)}
      {@const current = route?.view === view || (view === 'search' && route?.view === 'hit')}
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

  <h2 id="playlists-title" class="section-title">Playlists</h2>
  <div bind:this={playlistNav} class="scroller playlist-nav" data-scroller>
    {#if naming}
      <form class="px-1 py-1" onsubmit={finishNaming}>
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
      <button bind:this={createButton} type="button" class="nav-link h-10 w-full gap-3" onclick={startNaming}>
        <PlusIcon size={18} aria-hidden="true" />
        New playlist
      </button>
    {/if}
    {#if playlists?.length}
      <VirtualRows
        items={playlists}
        rowHeight={40}
        scrollToIndex={activePlaylistIndex}
        labelledby="playlists-title"
        key={(playlist) => playlist.id}
        class="playlist-nav-rows"
        rowClass="playlist-nav-row"
      >
        {#snippet row(playlist)}
          <a
            class="nav-link h-10 justify-between gap-3"
            href="#playlist/{playlist.id}"
            draggable="false"
            title={playlist.name}
            aria-label="{playlist.name}, playlist{playlist.importedFrom
              ? ` from ${SOURCE_NAMES[playlist.importedFrom]}`
              : ''}"
            aria-current={route?.view === 'playlist' && route.id === playlist.id ? 'page' : undefined}
            onclick={(event) => open(event, { view: 'playlist', id: playlist.id })}
          >
            <span class="min-w-0 truncate">{playlist.name}</span>
            {#if playlist.importedFrom}
              <SourceBadge source={playlist.importedFrom} badge={SOURCE_BADGES[playlist.importedFrom]} />
            {/if}
          </a>
        {/snippet}
      </VirtualRows>
    {:else if playlists}
      <p class="text-ink-faint px-3 py-2">No playlists yet</p>
    {/if}
  </div>

  {#if account}
    <AccountControl status={account} {youtube} {onsignin} {ondisconnect} {onresume} />
  {/if}
  {#if soundcloud}
    <SoundcloudControl
      status={soundcloud}
      onlogin={onsoundcloudlogin}
      ondisconnect={onsoundclouddisconnect}
      oncheck={onsoundcloudcheck}
      onresume={onsoundcloudresume}
    />
  {/if}
  {#if spotifyPlayback}
    <SpotifyPlaybackControl
      status={spotifyPlayback}
      onconnect={onplaybackconnect}
      ondisconnect={onplaybackdisconnect}
    />
  {/if}
</nav>
