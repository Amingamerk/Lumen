<!--
  A short name shown beside what it wraps, after a moment of hovering or as soon as
  the keyboard reaches it. The wrapped control keeps its own accessible name.
-->
<script lang="ts">
  import { onDestroy, type Snippet } from 'svelte';
  import type { Attachment } from 'svelte/attachments';

  interface Props {
    label: string;
    side?: 'top' | 'bottom';
    children: Snippet;
  }

  let { label, side = 'bottom', children }: Props = $props();

  const DELAY_MS = 500;
  const GAP = 8;
  let anchor: HTMLElement;
  let shown = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  function hide() {
    clearTimeout(timer);
    shown = false;
  }

  function later() {
    clearTimeout(timer);
    timer = setTimeout(() => (shown = true), DELAY_MS);
  }

  /** Only the keyboard's focus shows it; a click must not leave it behind. */
  function focused(event: FocusEvent) {
    if ((event.target as Element).matches(':focus-visible')) shown = true;
  }

  const place: Attachment<HTMLElement> = (tip) => {
    // In the top layer, so no scroller clips it. jsdom has no popovers, and
    // would hide an element marked as one.
    if (tip.showPopover) {
      tip.popover = 'manual';
      tip.showPopover();
    }
    const from = anchor.getBoundingClientRect();
    const { width, height } = tip.getBoundingClientRect();
    const middle = from.left + from.width / 2 - width / 2;
    const rawTop = side === 'top' ? from.top - height - GAP : from.bottom + GAP;
    tip.style.left = `${Math.max(GAP, Math.min(middle, window.innerWidth - width - GAP))}px`;
    tip.style.top = `${Math.max(GAP, Math.min(rawTop, window.innerHeight - height - GAP))}px`;
  };

  onDestroy(hide);
</script>

<span
  bind:this={anchor}
  class="tooltip-anchor"
  role="presentation"
  onpointerenter={later}
  onpointerleave={hide}
  onpointerdown={hide}
  onfocusin={focused}
  onfocusout={hide}
  onkeydown={(event) => event.key === 'Escape' && hide()}
>
  {@render children()}
  {#if shown}
    <span class="tooltip" role="tooltip" {@attach place}>{label}</span>
  {/if}
</span>
