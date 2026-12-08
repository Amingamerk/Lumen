<!--
  One section of a grid of cards, held in memory and drawn a window at a
  time: the covers line up under their heading, and the browser keeps only the
  rows near the view. How many fit across is measured from the width.
-->
<script lang="ts" generics="T">
  import type { Snippet } from 'svelte';
  import VirtualRows from './VirtualRows.svelte';

  interface Props {
    items: T[];
    /** The id of the heading that names the list. */
    labelledby: string;
    /** A stable key for an item. */
    key: (item: T) => string;
    /** Extra classes for each virtual row. */
    rowClass?: string;
    row: Snippet<[T]>;
  }

  let { items, labelledby, key, rowClass = '', row }: Props = $props();

  const MIN_CARD_WIDTH = 168;
  const COLUMN_GAP = 8;

  let viewport = $state<HTMLElement>();
  let columns = $state(1);
  let rowHeight = $state(MIN_CARD_WIDTH + 62);

  $effect(() => {
    const element = viewport;
    if (!element) return;

    const measure = () => {
      // card-grid extends 8px on either side; count those in.
      const width = element.clientWidth + 16;
      const nextColumns = Math.max(
        1,
        Math.floor((width + COLUMN_GAP) / (MIN_CARD_WIDTH + COLUMN_GAP)),
      );
      const cardWidth = (width - (nextColumns - 1) * COLUMN_GAP) / nextColumns;
      columns = nextColumns;
      // Square artwork, then the title, the muted line and the padding.
      rowHeight = Math.ceil(cardWidth + 62);
    };

    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  });
</script>

<div class="playlist-grid-viewport" bind:this={viewport}>
  <VirtualRows
    {items}
    {labelledby}
    {columns}
    {rowHeight}
    columnGap={COLUMN_GAP}
    {key}
    {rowClass}
    {row}
    class="card-grid"
  />
</div>
