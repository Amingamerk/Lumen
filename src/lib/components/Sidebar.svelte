<!--
  The library panel: Home, Discover and Library, "New playlist", then the
  library's lists and artists with their filters. Now Playing tucks it away whole
  and pulls it out again; there is no icon rail.
-->
<script lang="ts">
  import ArrowsDownUpIcon from '../icons/ArrowsDownUpIcon.svelte';
  import BooksIcon from '../icons/BooksIcon.svelte';
  import CheckIcon from '../icons/CheckIcon.svelte';
  import CompassIcon from '../icons/CompassIcon.svelte';
  import EyeSlashIcon from '../icons/EyeSlashIcon.svelte';
  import PencilSimpleIcon from '../icons/PencilSimpleIcon.svelte';
  import TrashIcon from '../icons/TrashIcon.svelte';
  import HeartIcon from '../icons/HeartIcon.svelte';
  import HouseIcon from '../icons/HouseIcon.svelte';
  import { tick, untrack } from 'svelte';
  import { releasePointerFocus } from '../focus';
  import type { LibraryArtist, PlaylistSummary, Route, SourceKind } from '../ipc';
  import {
    artistItems,
    itemLabel,
    itemLine,
    likedItems,
    playlistItems,
    SORT_NAMES,
    sortItems,
    type ItemKind,
    type LibraryItem,
    type LibrarySort,
    type LikedCounts,
  } from '../libraryItems';
  import { SOURCE_NAMES } from '../sources';
  import type { LibraryPart } from '../stores/library.svelte';
  import CoverArt from './CoverArt.svelte';
  import Chip from './ui/Chip.svelte';
  import ChromeIcon from './ui/ChromeIcon.svelte';
  import ContextMenu from './ui/ContextMenu.svelte';
  import IconButton from './ui/IconButton.svelte';
  import { MenuState } from './ui/menu.svelte';
  import VirtualRows from './VirtualRows.svelte';

  interface Props {
    /** `null` until Rust has said. */
    playlists: PlaylistSummary[] | null;
    route: Route | undefined;
    onnavigate: (route: Route) => void;
    /** Makes a playlist with this name and opens it. Says why, if it could not. */
    oncreate: (name: string) => Promise<string | null>;
    liked: LikedCounts;
    /** `null` until asked for and answered. */
    artists: LibraryArtist[] | null;
    /** Asks for the artists, while they are on show. */
    onwantartists: () => void;
    onartist: (name: string) => void;
    /** Opens the Library tab that holds a list of liked songs. */
    onliked: (part: LibraryPart) => void;
    /** Hides a playlist. Without it, the playlists have no menu. */
    onhide?: (playlistId: string) => void;
    /** Opens a playlist to rename it. */
    onrename?: (playlistId: string) => void;
    /** Asks to delete one of Lumen's own playlists. Imported ones have no Delete. */
    ondelete?: (playlistId: string) => void;
  }

  let {
    playlists,
    route,
    onnavigate,
    oncreate,
    liked,
    artists,
    onwantartists,
    onartist,
    onliked,
    onhide,
    onrename,
    ondelete,
  }: Props = $props();

  const destinations = [
    { view: 'home', label: 'Home', Icon: HouseIcon },
    { view: 'discover', label: 'Discover', Icon: CompassIcon },
    { view: 'library', label: 'Library', Icon: BooksIcon },
  ] as const;

  const KINDS: { value: ItemKind; label: string }[] = [
    { value: 'playlists', label: 'Playlists' },
    { value: 'artists', label: 'Artists' },
    { value: 'liked', label: 'Liked songs' },
  ];

  let kind = $state<ItemKind | null>(null);
  let source = $state<SourceKind | null>(null);
  let sort = $state<LibrarySort>('added');
  let filtering = $state(false);
  let typed = $state('');
  const sortMenu = new MenuState();
  const itemMenu = new MenuState();

  const shownKind = $derived(kind);

  // Artists have no date of their own: they come by name unless counted.
  const sorts = $derived<LibrarySort[]>(
    shownKind === 'artists' ? ['name', 'songs'] : ['added', 'newest', 'name', 'songs'],
  );
  const shownSort = $derived(sorts.includes(sort) ? sort : sorts[0]);

  /** Everything of the kind on show, the lists of liked songs first. */
  const ofKind = $derived.by((): LibraryItem[] => {
    if (shownKind === 'artists') return sortItems(artistItems(artists ?? []), shownSort);
    const pinned = shownKind === 'playlists' ? [] : likedItems(liked);
    const rest = shownKind === 'liked' ? [] : playlistItems(playlists ?? []);
    return [...pinned, ...sortItems(rest, shownSort)];
  });

  const sources = $derived(
    (Object.keys(SOURCE_NAMES) as SourceKind[]).filter((name) =>
      ofKind.some((item) => item.sources.includes(name)),
    ),
  );
  /** A source nothing here comes from filters nothing. */
  const shownSource = $derived(source && sources.includes(source) ? source : null);

  const items = $derived.by(() => {
    const wanted = typed.trim().toLocaleLowerCase();
    return ofKind.filter(
      (item) =>
        (!shownSource || item.sources.includes(shownSource)) &&
        (!wanted || item.name.toLocaleLowerCase().includes(wanted)),
    );
  });

  const listName = $derived(KINDS.find(({ value }) => value === shownKind)?.label ?? 'Playlists');

  /** What to say of an empty list; nothing while Rust has not answered. */
  const nothing = $derived.by(() => {
    if (shownKind === 'artists' ? !artists : !playlists) return null;
    if (ofKind.length > 0) return 'Nothing matches';
    if (shownKind === 'artists') return 'No artists yet';
    if (shownKind === 'liked') return 'No liked songs yet';
    return 'No playlists yet';
  });

  // Asked for only while on show, and again when the songs kept have changed.
  $effect(() => {
    if (shownKind !== 'artists') return;
    void [playlists, liked.lumen, liked.spotify, liked.soundcloud, liked.youtube];
    untrack(() => onwantartists());
  });

  const activeIndex = $derived.by(() => {
    if (route?.view !== 'playlist') return undefined;
    const index = items.findIndex((item) => item.kind === 'playlists' && item.id === route.id);
    return index >= 0 ? index : undefined;
  });

  let naming = $state(false);
  let name = $state('');
  /** Why the last try to make it failed. */
  let failure = $state<string | null>(null);
  /** Whether Rust is making it now: nothing more is sent. */
  let saving = false;
  /** Counts the boxes closed, so a late answer leaves a newer one alone. */
  let closed = 0;
  let box = $state<HTMLInputElement>();
  let nameFilter = $state<HTMLInputElement>();
  let list = $state<HTMLDivElement>();
  let createButton = $state<HTMLButtonElement>();

  async function startNaming() {
    naming = true;
    await tick();
    box?.focus();
  }

  async function finishNaming(event: SubmitEvent) {
    event.preventDefault();
    if (saving || !name.trim()) return;
    const asked = closed;
    saving = true;
    failure = null;
    const reason = await oncreate(name);
    if (asked !== closed) return;
    saving = false;
    if (reason) {
      failure = reason;
      return;
    }
    cancelNaming();
    await tick();
    const current = list?.querySelector<HTMLAnchorElement>('a[aria-current="page"]');
    (current ?? createButton)?.focus();
  }

  function cancelNaming() {
    closed += 1;
    saving = false;
    failure = null;
    name = '';
    naming = false;
  }

  /** A newly filtered list starts at its top. */
  function toTop() {
    if (list) list.scrollTop = 0;
  }

  function pickKind(value: ItemKind) {
    kind = kind === value ? null : value;
    toTop();
  }

  function pickSource(value: SourceKind) {
    source = shownSource === value ? null : value;
    toTop();
  }

  async function toggleFiltering() {
    filtering = !filtering;
    typed = '';
    if (!filtering) return;
    await tick();
    nameFilter?.focus();
  }

  function showSorts(event: MouseEvent) {
    sortMenu.show(
      event,
      'Sort your library',
      sorts.map((value) => ({
        label: SORT_NAMES[value],
        Icon: value === shownSort ? CheckIcon : ArrowsDownUpIcon,
        onselect: () => {
          sort = value;
          toTop();
        },
      })),
    );
  }

  /** Rust owns the route, so the link never changes the page by itself. */
  function open(event: MouseEvent, next: Route) {
    event.preventDefault();
    onnavigate(next);
  }
</script>

{#snippet face(item: LibraryItem)}
  <span class="library-cover" data-round={item.kind === 'artists' ? '' : undefined}>
    {#if item.kind === 'liked'}
      <span class="liked-cover" data-source={item.from ?? undefined}>
        <HeartIcon size={18} weight="fill" aria-hidden="true" />
      </span>
    {:else}
      <CoverArt title={item.name} trackId={item.cover} />
    {/if}
  </span>
  <span class="flex min-w-0 flex-col">
      <span class="text-ink truncate font-semibold">{item.name}</span>
      <span class="text-ink-faint truncate text-[13px]">{itemLine(item)}</span>
  </span>
{/snippet}

<nav class="sidebar scroller" aria-label="Main">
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
          <Icon size={24} weight={current ? 'fill' : 'regular'} aria-hidden="true" />
          {label}
        </a>
      </li>
    {/each}
  </ul>

  <div class="sidebar-rule"></div>
  <h2 id="library-list-title" class="sr-only">{listName}</h2>
  {#if naming}
    <form class="mb-3 shrink-0 px-1 py-0.5" onsubmit={finishNaming}>
      <input
        bind:this={box}
        bind:value={name}
        class="picker-name w-full"
        type="text"
        name="new-playlist"
        aria-label="Name of the new playlist"
        aria-invalid={failure ? 'true' : undefined}
        aria-describedby={failure ? 'new-playlist-failure' : undefined}
        placeholder="Name, then Enter…"
        autocomplete="off"
        spellcheck="false"
        onkeydown={(event) => event.key === 'Escape' && cancelNaming()}
        onblur={() => !name.trim() && cancelNaming()}
      />
      {#if failure}
        <!-- No alert of its own: the banner above the page already reads the reason out. -->
        <p id="new-playlist-failure" class="text-ember mt-1 text-[13px] break-words">{failure}</p>
      {/if}
    </form>
  {:else}
    <button
      bind:this={createButton}
      type="button"
      class="new-playlist"
      onclick={startNaming}
    >
      <ChromeIcon name="plus" />
      New playlist
    </button>
  {/if}

  <div class="library-chips" role="group" aria-label="Filter your library">
    <div class="library-chip-row">
      {#each KINDS as { value, label } (value)}
        <Chip selected={kind === value} onselect={() => pickKind(value)}>{label}</Chip>
      {/each}
    </div>
    {#if sources.length}
      <div class="library-chip-row">
        {#each sources as value (value)}
          <Chip selected={shownSource === value} onselect={() => pickSource(value)}>
            {SOURCE_NAMES[value]}
          </Chip>
        {/each}
      </div>
    {/if}
  </div>

  <div class="library-tools">
    <IconButton
      label="Search your library"
      size="sm"
      aria-expanded={filtering}
      onclick={() => void toggleFiltering()}
    >
      <ChromeIcon name="searchSmall" />
    </IconButton>
    {#if filtering}
      <input
        bind:this={nameFilter}
        bind:value={typed}
        class="library-search"
        type="text"
        name="library-search"
        aria-label="Name in your library"
        placeholder="Name…"
        autocomplete="off"
        spellcheck="false"
        oninput={toTop}
        onkeydown={(event) => event.key === 'Escape' && void toggleFiltering()}
      />
    {/if}
    <button
      type="button"
      class="library-sort"
      aria-haspopup="menu"
      onclick={(event) => {
        releasePointerFocus(event);
        showSorts(event);
      }}
    >
      <span class="sr-only">Sort:</span>
      {SORT_NAMES[shownSort]}
      <ChromeIcon name="sort" />
    </button>
  </div>

  <div bind:this={list} class="scroller playlist-nav" data-scroller>
    {#if items.length}
      <VirtualRows
        {items}
        rowHeight={52}
        scrollToIndex={activeIndex}
        labelledby="library-list-title"
        key={(item) => item.key}
        class="playlist-nav-rows"
        rowClass="playlist-nav-row"
      >
        {#snippet row(item)}
          {#if item.kind === 'artists'}
            <button
              type="button"
              class="nav-link library-item"
              title={item.name}
              aria-label={itemLabel(item)}
              onclick={() => onartist(item.name)}
            >
              {@render face(item)}
            </button>
          {:else}
            <a
              class="nav-link library-item"
              href={item.kind === 'liked' ? '#library' : `#playlist/${item.id}`}
              draggable="false"
              title={item.name}
              aria-label={itemLabel(item)}
              {...item.kind === 'playlists' && onhide
                ? itemMenu.handler(item.name, [
                    ...(onrename
                      ? [
                          {
                            label: 'Rename',
                            Icon: PencilSimpleIcon,
                            onselect: () => onrename(item.id),
                          },
                        ]
                      : []),
                    {
                      label: 'Hide playlist',
                      Icon: EyeSlashIcon,
                      onselect: () => onhide(item.id),
                    },
                    // Imported playlists are hidden, not deleted.
                    ...(ondelete && !item.from
                      ? [
                          {
                            label: 'Delete playlist',
                            Icon: TrashIcon,
                            onselect: () => ondelete(item.id),
                          },
                        ]
                      : []),
                  ])
                : {}}
              aria-current={item.kind === 'playlists' &&
              route?.view === 'playlist' &&
              route.id === item.id
                ? 'page'
                : undefined}
              onclick={(event) => {
                if (item.kind === 'liked') {
                  event.preventDefault();
                  onliked(item.part);
                } else {
                  open(event, { view: 'playlist', id: item.id });
                }
              }}
            >
              {@render face(item)}
            </a>
          {/if}
        {/snippet}
      </VirtualRows>
    {:else if nothing}
      <p class="text-ink-faint px-3 py-2">{nothing}</p>
    {/if}
  </div>
</nav>

{#if itemMenu.open}
  <ContextMenu {...itemMenu.open} onclose={() => itemMenu.close()} />
{/if}

{#if sortMenu.open}
  <ContextMenu {...sortMenu.open} onclose={() => sortMenu.close()} />
{/if}
