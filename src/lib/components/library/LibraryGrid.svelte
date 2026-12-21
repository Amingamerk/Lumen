<script lang="ts">
  import HeartIcon from 'phosphor-svelte/lib/HeartIcon';
  import CoverArt from '../CoverArt.svelte';
  import LibraryCollectionSection from '../LibraryCollectionSection.svelte';
  import SourceBadge from '../SourceBadge.svelte';
  import Card from '../ui/Card.svelte';
  import { countLabel } from '../../format';
  import {
    itemLabel,
    itemLine,
    type ArtistItem,
    type LibraryItem,
    type LikedItem,
    type PlaylistItem,
  } from '../../libraryItems';
  import { SOURCE_BADGES, SOURCE_NAMES } from '../../sources';
  import type { LibraryKind, LibraryViewMode } from './LibraryToolbar.svelte';

  interface Props {
    kind: LibraryKind;
    view: LibraryViewMode;
    shownLiked: LikedItem[];
    shownPlaylists: PlaylistItem[];
    shownArtists: ArtistItem[];
    onopenliked: (item: LikedItem) => void;
    onopenplaylist: (id: string) => void;
    onartist: (name: string) => void;
  }

  let {
    kind,
    view,
    shownLiked,
    shownPlaylists,
    shownArtists,
    onopenliked,
    onopenplaylist,
    onartist,
  }: Props = $props();

  /** On the whole library the liked lists lead the Playlists grid instead of standing alone. */
  const folded = $derived(kind === 'all');
  const playlistTiles = $derived<(LikedItem | PlaylistItem)[]>(
    folded ? [...shownLiked, ...shownPlaylists] : shownPlaylists,
  );
</script>

{#snippet likedTile(item: LikedItem)}
  <Card title={item.name} label={itemLabel(item)} onplay={() => onopenliked(item)}>
    {#snippet cover()}
      <span class="liked-cover" data-source={item.from ?? undefined}>
        <HeartIcon size={18} weight="fill" aria-hidden="true" />
      </span>
    {/snippet}
    {#snippet subtitle()}
      <span class="min-w-0 truncate">{countLabel(item.count, 'song', 'songs')}</span>
      {#if item.from}
        <SourceBadge source={item.from} badge={SOURCE_BADGES[item.from]} />
      {/if}
    {/snippet}
  </Card>
{/snippet}

{#snippet playlistTile(item: PlaylistItem)}
  <Card
    title={item.name}
    label={`${item.name}, playlist${item.from ? ` from ${SOURCE_NAMES[item.from]}` : ''}, ${countLabel(item.count, 'song', 'songs')}`}
    href="#playlist/{item.id}"
    onopen={() => onopenplaylist(item.id)}
  >
    {#snippet cover()}
      <CoverArt title={item.name} trackId={item.cover} size={300} />
    {/snippet}
    {#snippet subtitle()}
      <span class="min-w-0 truncate">{countLabel(item.count, 'song', 'songs')}</span>
      {#if item.from}
        <SourceBadge source={item.from} badge={SOURCE_BADGES[item.from]} />
      {/if}
    {/snippet}
  </Card>
{/snippet}

{#snippet artistTile(item: ArtistItem)}
  <Card
    title={item.name}
    label={`Search for ${item.name}, artist`}
    round
    onplay={() => onartist(item.name)}
  >
    {#snippet cover()}
      <CoverArt title={item.name} trackId={item.cover} size={300} />
    {/snippet}
    {#snippet subtitle()}
      <span class="min-w-0 truncate">{countLabel(item.count, 'song', 'songs')}</span>
    {/snippet}
  </Card>
{/snippet}

{#snippet rowFace(item: LibraryItem)}
  {#if item.kind === 'liked'}
    <span class="library-cover">
      <span class="liked-cover" data-source={item.from ?? undefined}>
        <HeartIcon size={18} weight="fill" aria-hidden="true" />
      </span>
    </span>
  {:else}
    <span class="library-cover" data-round={item.kind === 'artists' ? '' : undefined}>
      <CoverArt title={item.name} trackId={item.cover} />
    </span>
  {/if}
  <span class="flex min-w-0 flex-col">
    <span class="text-ink truncate font-semibold">{item.name}</span>
    <span class="text-ink-faint truncate text-[13px]">{itemLine(item)}</span>
  </span>
{/snippet}

{#snippet mixedTile(item: LikedItem | PlaylistItem)}
  {#if item.kind === 'liked'}
    {@render likedTile(item)}
  {:else}
    {@render playlistTile(item)}
  {/if}
{/snippet}

{#if shownLiked.length && !folded}
  <LibraryCollectionSection
    id="library-liked-songs"
    title={kind === 'liked' ? 'Imported liked songs' : 'Liked songs'}
    items={shownLiked}
    {view}
    card={likedTile}
  >
    {#snippet listRow(item: LikedItem)}
      <button
        type="button"
        class="nav-link library-item"
        aria-label={itemLabel(item)}
        onclick={() => onopenliked(item)}
      >
        {@render rowFace(item)}
      </button>
    {/snippet}
  </LibraryCollectionSection>
{/if}

{#if (kind === 'all' || kind === 'playlists') && playlistTiles.length}
  <LibraryCollectionSection
    id="library-playlists"
    title="Playlists"
    items={playlistTiles}
    {view}
    card={mixedTile}
  >
    {#snippet listRow(item: LikedItem | PlaylistItem)}
      {#if item.kind === 'liked'}
        <button
          type="button"
          class="nav-link library-item"
          aria-label={itemLabel(item)}
          onclick={() => onopenliked(item)}
        >
          {@render rowFace(item)}
        </button>
      {:else}
        <a
          class="nav-link library-item"
          href="#playlist/{item.id}"
          draggable="false"
          aria-label={itemLabel(item)}
          onclick={(event) => {
            event.preventDefault();
            onopenplaylist(item.id);
          }}
        >
          {@render rowFace(item)}
        </a>
      {/if}
    {/snippet}
  </LibraryCollectionSection>
{/if}

{#if (kind === 'all' || kind === 'artists') && shownArtists.length}
  <LibraryCollectionSection
    id="library-artists"
    title="Artists"
    items={shownArtists}
    {view}
    card={artistTile}
  >
    {#snippet listRow(item: ArtistItem)}
      <button
        type="button"
        class="nav-link library-item"
        aria-label={`Search for ${item.name}, artist`}
        onclick={() => onartist(item.name)}
      >
        {@render rowFace(item)}
      </button>
    {/snippet}
  </LibraryCollectionSection>
{/if}
