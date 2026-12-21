<script module lang="ts">
  export type LibraryKind = 'all' | 'playlists' | 'artists' | 'liked' | 'stats';
  export type LibraryViewMode = 'grid' | 'list';
</script>

<script lang="ts">
  import ArrowsDownUpIcon from 'phosphor-svelte/lib/ArrowsDownUpIcon';
  import CheckIcon from 'phosphor-svelte/lib/CheckIcon';
  import ListIcon from 'phosphor-svelte/lib/ListIcon';
  import TableIcon from 'phosphor-svelte/lib/TableIcon';
  import Chip from '../ui/Chip.svelte';
  import ContextMenu from '../ui/ContextMenu.svelte';
  import IconButton from '../ui/IconButton.svelte';
  import Tooltip from '../ui/Tooltip.svelte';
  import { MenuState } from '../ui/menu.svelte';
  import { releasePointerFocus } from '../../focus';
  import type { SourceKind } from '../../ipc';
  import { SORT_NAMES, type LibrarySort } from '../../libraryItems';
  import { SOURCE_NAMES } from '../../sources';

  interface Props {
    kind: LibraryKind;
    source: SourceKind | null;
    sort: LibrarySort;
    view: LibraryViewMode;
    onpickkind: (next: LibraryKind) => void;
    onpicksource: (next: SourceKind | null) => void;
    onsort: (next: LibrarySort) => void;
    ontoggleview: () => void;
  }

  let { kind, source, sort, view, onpickkind, onpicksource, onsort, ontoggleview }: Props =
    $props();

  const KINDS: { value: LibraryKind; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'playlists', label: 'Playlists' },
    { value: 'artists', label: 'Artists' },
    { value: 'liked', label: 'Liked songs' },
    { value: 'stats', label: 'Stats' },
  ];
  const SORTS: readonly LibrarySort[] = ['newest', 'name', 'songs'];
  const sortMenu = new MenuState();

  function showSorts(event: MouseEvent) {
    sortMenu.show(
      event,
      'Sort your library',
      SORTS.map((value) => ({
        label: SORT_NAMES[value],
        Icon: value === sort ? CheckIcon : ArrowsDownUpIcon,
        onselect: () => onsort(value),
      })),
    );
  }
</script>

<div class="library-toolbar">
  <fieldset class="library-tabs">
    <legend class="sr-only">Show your library</legend>
    {#each KINDS as { value, label } (value)}
      <label class="library-tab" data-selected={kind === value ? '' : undefined}>
        <input
          class="sr-only"
          type="radio"
          name="library-part"
          {value}
          checked={kind === value}
          onchange={() => onpickkind(value)}
          onclick={(event) => {
            if (event.detail > 0) event.currentTarget.blur();
          }}
        />
        {label}
      </label>
    {/each}
  </fieldset>
  {#if kind !== 'stats'}
    <div class="library-filters">
      <fieldset class="library-chips library-source-set">
        <legend class="sr-only">Filter by source</legend>
        {#each Object.keys(SOURCE_NAMES) as SourceKind[] as sourceKind (sourceKind)}
          <Chip
            selected={source === sourceKind}
            onselect={() => onpicksource(source === sourceKind ? null : sourceKind)}
          >
            {SOURCE_NAMES[sourceKind]}
          </Chip>
        {/each}
      </fieldset>
      <div class="library-tools-page">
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
          {SORT_NAMES[sort]}
          <ArrowsDownUpIcon size={14} aria-hidden="true" />
        </button>
        <Tooltip label={view === 'grid' ? 'Show as a list' : 'Show as a grid'}>
          <IconButton
            label={view === 'grid' ? 'Show the library as a list' : 'Show the library as a grid'}
            size="sm"
            aria-pressed={view === 'list' || undefined}
            onclick={ontoggleview}
          >
            {#if view === 'grid'}
              <ListIcon size={20} aria-hidden="true" />
            {:else}
              <TableIcon size={20} aria-hidden="true" />
            {/if}
          </IconButton>
        </Tooltip>
      </div>
    </div>
  {/if}
</div>

{#if sortMenu.open}
  <ContextMenu {...sortMenu.open} onclose={() => sortMenu.close()} />
{/if}

<style>
  /* View tabs: an underline bar apart from the source filters on the right. */
  .library-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 8px 24px;
    margin: 16px 0 20px;
    border-bottom: 1px solid var(--color-edge);
  }

  .library-tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 24px;
  }

  .library-tab {
    margin-bottom: -1px;
    padding: 10px 2px;
    border-bottom: 2px solid transparent;
    color: var(--color-ink-soft, var(--color-ink));
    font-family: var(--font-display);
    font-size: 1rem;
    font-weight: 700;
    cursor: pointer;
    user-select: none;
  }

  .library-tab:hover {
    color: var(--color-ink);
  }

  .library-tab[data-selected] {
    border-bottom-color: var(--color-lume);
    color: var(--color-lume-hi);
  }

  .library-tab:has(input:focus-visible) {
    outline: 2px solid var(--color-lume-hi);
    outline-offset: 2px;
  }

  .library-filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px 16px;
    margin-left: auto;
    padding-bottom: 6px;
  }

  .library-tools-page {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-left: 16px;
    border-left: 1px solid var(--color-edge);
  }
</style>
