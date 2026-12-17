<!-- A single Library collection section that toggles cleanly between grid cards and virtual list rows. -->
<script lang="ts" generics="T extends { key: string }">
  import type { Snippet } from 'svelte';
  import ItemGrid from './ItemGrid.svelte';
  import VirtualRows from './VirtualRows.svelte';

  interface Props {
    id: string;
    title: string;
    items: T[];
    view: 'grid' | 'list';
    card: Snippet<[T]>;
    listRow: Snippet<[T]>;
  }

  let { id, title, items, view, card, listRow }: Props = $props();
</script>

<section class="library-section" aria-labelledby={id}>
  <h2 {id} class="shelf-title mb-2">{title}</h2>
  {#if view === 'grid'}
    <ItemGrid
      {items}
      labelledby={id}
      key={(item) => item.key}
      rowClass="library-card-item"
    >
      {#snippet row(item: T)}
        {@render card(item)}
      {/snippet}
    </ItemGrid>
  {:else}
    <VirtualRows
      {items}
      rowHeight={64}
      labelledby={id}
      key={(item) => item.key}
      rowClass="library-row"
    >
      {#snippet row(item: T)}
        {@render listRow(item)}
      {/snippet}
    </VirtualRows>
  {/if}
</section>

<style>
  .library-section {
    /* The grids bleed 8px either side; the headings do not. */
    margin-inline: -8px;
    padding-inline: 8px;
  }
</style>
