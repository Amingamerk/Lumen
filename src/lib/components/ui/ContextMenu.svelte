<!--
  A menu at a point of the window, in the top layer so no scroller clips it. The
  arrows move in it, Escape and Tab close it, so does a press elsewhere, and the
  focus goes back to what had it.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import type { OpenMenu } from './menu.svelte';

  interface Props extends OpenMenu {
    onclose: () => void;
  }

  let { x, y, label, items, onclose }: Props = $props();

  const EDGE = 8;
  let menu: HTMLElement;
  let opener: Element | null = null;
  let left = $state(0);
  let top = $state(0);

  const buttons = () => [...menu.querySelectorAll<HTMLButtonElement>('button:not([disabled])')];

  onMount(() => {
    opener = document.activeElement;
    // jsdom has no popovers, and would hide an element marked as one.
    if (menu.showPopover) {
      menu.popover = 'manual';
      menu.showPopover();
    }
  });

  $effect(() => {
    // Recompute position and focus whenever coordinates or items change while mounted.
    const nextX = x;
    const nextY = y;
    void items;
    if (!menu) return;
    if (document.activeElement && !menu.contains(document.activeElement)) {
      opener = document.activeElement;
    }
    const { width, height } = menu.getBoundingClientRect();
    left = Math.max(EDGE, Math.min(nextX, window.innerWidth - width - EDGE));
    top = Math.max(EDGE, Math.min(nextY, window.innerHeight - height - EDGE));
    (buttons()[0] ?? menu).focus();
  });

  function close(restore: boolean) {
    if (restore && opener instanceof HTMLElement && opener.isConnected) opener.focus();
    onclose();
  }

  function onkeydown(event: KeyboardEvent) {
    const all = buttons();
    if (all.length === 0) {
      if (event.key === 'Escape' || event.key === 'Tab') close(true);
      return;
    }
    const at = all.indexOf(document.activeElement as HTMLButtonElement);
    const to = {
      ArrowDown: (at + 1) % all.length,
      ArrowUp: (at <= 0 ? all.length : at) - 1,
      Home: 0,
      End: all.length - 1,
    }[event.key];
    if (to !== undefined) all[to]?.focus();
    else if (event.key === 'Escape' || event.key === 'Tab') close(true);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }

  function outside(event: Event) {
    if (!menu.contains(event.target as Node)) close(false);
  }
</script>

<svelte:window
  onpointerdowncapture={outside}
  onscrollcapture={outside}
  onresize={() => close(false)}
  onblur={() => close(false)}
/>

<div
  bind:this={menu}
  class="context-menu"
  role="menu"
  tabindex="-1"
  aria-label={label}
  style:left="{left}px"
  style:top="{top}px"
  {onkeydown}
  oncontextmenu={(event) => event.preventDefault()}
>
  {#each items as { label: text, Icon, onselect, disabled, separated }, index (index)}
    {#if separated}<div class="context-separator" role="separator"></div>{/if}
    <button
      type="button"
      class="context-item"
      role="menuitem"
      tabindex="-1"
      {disabled}
      onpointerenter={(event) => event.currentTarget.focus()}
      onclick={() => {
        // The focus goes back first, so a dialog the choice opens returns to it.
        close(true);
        onselect();
      }}
    >
      {#if Icon}<Icon size={16} aria-hidden="true" />{/if}
      <span class="min-w-0 truncate">{text}</span>
    </button>
  {/each}
</div>
