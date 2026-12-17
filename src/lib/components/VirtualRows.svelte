<!--
  A list held in memory (or indexed by `count`), drawn a window at a time: only the rows near the
  view are in the DOM. It scrolls with the page, in the nearest `[data-scroller]`. Each visual row
  is as tall as `rowHeight`; the `row` snippet draws an item inside its `<li>`.
-->
<script lang="ts" generics="T = number">
  import type { Attachment } from 'svelte/attachments';
  import type { Snippet } from 'svelte';
  import { rowRange } from '../virtual';

  interface Props {
    items?: T[];
    /** Number of virtual rows when indexing directly by position without allocating an array. */
    count?: number;
    rowHeight: number;
    /** The id of the heading that names the list. */
    labelledby: string;
    /** A stable key for an item; defaults to `String` for index mode. */
    key?: (item: T) => string;
    /** Extra classes for each row. */
    rowClass?: string;
    /** Extra attributes for each row. */
    rowData?: (item: T) => string | undefined;
    class?: string;
    /** Number of items laid out side by side in each virtual row. */
    columns?: number;
    /** Space between columns when `columns` is greater than one. */
    columnGap?: number;
    /** Scrolls this item into view when its index changes. */
    scrollToIndex?: number;
    /** Told which rows are near the view, from `start` up to `end`. */
    onrange?: (start: number, end: number) => void;
    row: Snippet<[T]>;
  }

  let {
    items,
    count,
    rowHeight,
    labelledby,
    key = (item: T) => String(item),
    rowClass = '',
    rowData,
    class: className = '',
    columns = 1,
    columnGap = 8,
    scrollToIndex,
    onrange,
    row,
  }: Props = $props();

  const OVERSCAN = 8;

  let scrolled = $state.raw(0);
  let viewport = $state.raw(0);
  let listElement = $state<HTMLElement>();

  const totalItems = $derived(count ?? items?.length ?? 0);
  const rowCount = $derived(Math.ceil(totalItems / columns));
  const range = $derived(
    rowRange({ scrolled, viewport, rowHeight, total: rowCount, overscan: OVERSCAN }),
  );
  const firstItem = $derived(range.start * columns);
  const lastItem = $derived(Math.min(range.end * columns, totalItems));
  const shown = $derived.by((): T[] => {
    if (items) return items.slice(firstItem, lastItem);
    return Array.from(
      { length: Math.max(0, lastItem - firstItem) },
      (_, offset) => (firstItem + offset) as T,
    );
  });

  $effect(() => onrange?.(range.start, range.end));

  $effect(() => {
    const index = scrollToIndex;
    const list = listElement;
    if (index === undefined || index < 0 || index >= totalItems || !list) return;

    const scroller = list.closest<HTMLElement>('[data-scroller]');
    if (!scroller || scroller.clientHeight === 0) return;

    const listTop =
      list.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop;
    const itemTop = listTop + Math.floor(index / columns) * rowHeight;
    const itemBottom = itemTop + rowHeight;
    const viewTop = scroller.scrollTop;
    const viewBottom = viewTop + scroller.clientHeight;

    if (itemTop < viewTop) {
      scroller.scrollTop = itemTop;
      measure(scroller, list);
    } else if (itemBottom > viewBottom) {
      scroller.scrollTop = itemBottom - scroller.clientHeight;
      measure(scroller, list);
    }
  });

  function measure(scroller: HTMLElement, list: HTMLElement) {
    scrolled = scroller.getBoundingClientRect().top - list.getBoundingClientRect().top;
    viewport = scroller.clientHeight;
  }

  /** Follows how much of the list is in view. */
  const follow: Attachment<HTMLElement> = (list) => {
    const scroller = list.closest<HTMLElement>('[data-scroller]');
    if (!scroller) return;

    const onscroll = () => measure(scroller, list);
    scroller.addEventListener('scroll', onscroll, { passive: true });
    // Also measures once as soon as it starts watching.
    const resizes = new ResizeObserver(onscroll);
    resizes.observe(scroller);

    return () => {
      scroller.removeEventListener('scroll', onscroll);
      resizes.disconnect();
    };
  };
</script>

<!-- As tall as the whole list, so the scrollbar is true. Rows are placed in it. -->
<ul
  class="vlist {className}"
  aria-labelledby={labelledby}
  style:height="{rowCount * rowHeight}px"
  bind:this={listElement}
  {@attach follow}
>
  {#each shown as item, at (key(item))}
    {@const position = firstItem + at}
    {@const column = position % columns}
    {@const rowPosition = Math.floor(position / columns)}
    <li
      class="vrow {rowClass}"
      data-kind={rowData?.(item)}
      aria-posinset={position + 1}
      aria-setsize={totalItems}
      style:height="{rowHeight}px"
      style:left={columns > 1 ? `calc(${(column * 100) / columns}% + ${(column * columnGap) / columns}px)` : undefined}
      style:width={columns > 1 ? `calc(${100 / columns}% - ${((columns - 1) * columnGap) / columns}px)` : undefined}
      style:transform="translateY({rowPosition * rowHeight}px)"
    >
      {@render row(item)}
    </li>
  {/each}
</ul>
