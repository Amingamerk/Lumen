<!--
  A titled row that scrolls sideways: cards, or with `layout="songs"` song rows four
  deep. Buttons step through it a page at a time when not everything fits.
-->
<script lang="ts">
  import CaretLeftIcon from 'phosphor-svelte/lib/CaretLeftIcon';
  import CaretRightIcon from 'phosphor-svelte/lib/CaretRightIcon';
  import type { Snippet } from 'svelte';
  import { releasePointerFocus } from '../../focus';
  import IconButton from './IconButton.svelte';

  interface Props {
    title: string;
    /** A small line above the title. */
    eyebrow?: string;
    /** A small round picture beside the title. */
    avatar?: Snippet;
    /** The items, each in an `<li>`. */
    children: Snippet;
    /** Cards in one row, or song rows in columns. */
    layout?: 'cards' | 'songs';
    /** Where the button beside the arrows goes. Without it there is no button. */
    onall?: () => void;
    /** What that button says. */
    allLabel?: string;
    /** Plays the whole shelf. Without it there is no "Play all" button. */
    onplayall?: () => void;
  }

  let {
    title,
    eyebrow,
    avatar,
    children,
    layout = 'cards',
    onall,
    allLabel = 'Show all',
    onplayall,
  }: Props = $props();

  const uid = $props.id();
  let row: HTMLElement | undefined;
  /** Whether the row overflows, and which way it can still move. */
  let room = $state.raw({ overflowing: false, back: false, forward: false });

  function measure(element: HTMLElement) {
    const end = element.scrollWidth - element.clientWidth;
    // A pixel of slack for fractional scroll positions.
    room = {
      overflowing: end > 1,
      back: element.scrollLeft > 1,
      forward: element.scrollLeft < end - 1,
    };
  }

  /** Measures again when the row scrolls, is resized or gets other cards. */
  function watch(element: HTMLElement) {
    row = element;
    const update = () => measure(element);
    // jsdom has no ResizeObserver.
    const resizes = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(update);
    resizes?.observe(element);
    const cards = new MutationObserver(update);
    cards.observe(element, { childList: true });
    element.addEventListener('scroll', update, { passive: true });
    update();

    return () => {
      resizes?.disconnect();
      cards.disconnect();
      element.removeEventListener('scroll', update);
    };
  }

  /** Moves one row width. The stylesheet decides whether it glides. */
  function step(direction: 1 | -1) {
    if (row && (direction === 1 ? room.forward : room.back)) {
      row.scrollBy({ left: direction * row.clientWidth });
    }
  }
</script>

<section class="shelf" aria-labelledby="{uid}-title">
  <div class="shelf-head">
    <div class="flex min-w-0 items-center gap-4">
      {#if avatar}
        <div class="shelf-avatar" aria-hidden="true">{@render avatar()}</div>
      {/if}
      <div class="min-w-0">
        {#if eyebrow}
          <p class="shelf-eyebrow">{eyebrow}</p>
        {/if}
        <h2 id="{uid}-title" class="shelf-title">{title}</h2>
      </div>
    </div>
    <div class="flex items-center gap-3">
      {#if onplayall}
        <button
          type="button"
          class="show-all"
          onclick={(event) => {
            releasePointerFocus(event);
            onplayall();
          }}
        >
          Play all<span class="sr-only"> {title}</span>
        </button>
      {/if}
      {#if onall}
        <button
          type="button"
          class="show-all"
          onclick={(event) => {
            releasePointerFocus(event);
            onall();
          }}
        >
          {allLabel}<span class="sr-only"> {title}</span>
        </button>
      {/if}
      {#if room.overflowing}
        <div class="flex gap-2">
          <IconButton
            label="Scroll {title} back"
            variant="raised"
            aria-disabled={!room.back}
            onclick={() => step(-1)}
          >
            <CaretLeftIcon size={16} weight="bold" aria-hidden="true" />
          </IconButton>
          <IconButton
            label="Scroll {title} forward"
            variant="raised"
            aria-disabled={!room.forward}
            onclick={() => step(1)}
          >
            <CaretRightIcon size={16} weight="bold" aria-hidden="true" />
          </IconButton>
        </div>
      {/if}
    </div>
  </div>

  <ul class="shelf-row" data-layout={layout} {@attach watch}>
    {@render children()}
  </ul>
</section>
