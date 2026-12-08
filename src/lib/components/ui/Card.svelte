<!--
  A square cover, a title and one muted line. Pressing anywhere opens it (with
  `href` and `onopen`) or else plays it (with `onplay`). On hover a round play
  button slides up over the cover: a button of its own on a card that opens,
  only a sign of what a press does on a card that plays.
-->
<script lang="ts">
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import BooksIcon from 'phosphor-svelte/lib/BooksIcon';
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import { releasePointerFocus } from '../../focus';
  import { MenuState, type MenuItem } from './menu.svelte';
  import ContextMenu from './ContextMenu.svelte';

  interface Props extends Omit<HTMLAttributes<HTMLDivElement>, 'title'> {
    title: string;
    /** The accessible name of pressing the card. The title when absent. */
    label?: string;
    cover: Snippet;
    subtitle?: Snippet;
    /** A round cover, as artists have. */
    round?: boolean;
    href?: string;
    /** Opens the card's page. Rust owns the route, so the link itself goes nowhere. */
    onopen?: () => void;
    onplay?: () => void;
    /** The accessible name of the play button on a card that opens. */
    playLabel?: string;
    /** Switched off: greyed out, with nothing to press. */
    off?: boolean;
    onmenu?: MenuItem[] | (() => MenuItem[]);
    items?: MenuItem[] | (() => MenuItem[]);
  }

  let {
    title,
    label,
    cover,
    subtitle,
    round = false,
    href,
    onopen,
    onplay,
    playLabel,
    off = false,
    onmenu,
    items,
    class: className,
    ...rest
  }: Props = $props();

  const opens = $derived(href !== undefined && onopen !== undefined);
  const cardMenu = new MenuState();

  const defaultItems = $derived.by(() => {
    const list: MenuItem[] = [];
    if (!off && onplay) {
      list.push({
        label: 'Play',
        Icon: PlayIcon,
        onselect: onplay,
      });
    }
    if (!off && (onopen || href)) {
      list.push({
        label: 'Open',
        Icon: BooksIcon,
        onselect: () => {
          onopen?.();
        },
      });
    }
    return list;
  });

  const menuItems = $derived.by(() => {
    const custom = onmenu ?? items;
    if (custom) return typeof custom === 'function' ? custom() : custom;
    return defaultItems;
  });
</script>

<div
  {...rest}
  class={['card', off && 'card-off', className]}
  title={off ? title : undefined}
  data-round={round || undefined}
  {...(!off ? cardMenu.handler(title, menuItems) : {})}
>
  <div class="card-cover">
    {@render cover()}
    {#if !off && onplay}
      {#if opens}
        <button
          type="button"
          class="card-play"
          aria-label={playLabel ?? `Play ${title}`}
          onclick={(event) => {
            releasePointerFocus(event);
            onplay();
          }}
        >
          <PlayIcon size={20} weight="fill" aria-hidden="true" />
        </button>
      {:else}
        <span class="card-play" data-sign aria-hidden="true">
          <PlayIcon size={20} weight="fill" aria-hidden="true" />
        </span>
      {/if}
    {/if}
  </div>
  <span class="card-title">{title}</span>
  {#if subtitle}
    <span class="card-meta">{@render subtitle()}</span>
  {/if}

  <!-- Lies over the whole card. -->
  {#if !off && opens}
    <a
      class="card-hit"
      {href}
      draggable="false"
      {title}
      aria-label={label ?? title}
      onclick={(event) => {
        event.preventDefault();
        onopen?.();
      }}
    ></a>
  {:else if !off && onplay}
    <button
      type="button"
      class="card-hit"
      {title}
      aria-label={label ?? title}
      onclick={(event) => {
        releasePointerFocus(event);
        onplay();
      }}
    ></button>
  {/if}
  {#if cardMenu.open}
    <ContextMenu {...cardMenu.open} onclose={() => cardMenu.close()} />
  {/if}
</div>
