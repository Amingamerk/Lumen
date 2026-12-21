<!-- A collapsed list under a heading with its count, so a long list never stretches Settings. -->
<script lang="ts">
  import CaretRightIcon from 'phosphor-svelte/lib/CaretRightIcon';
  import type { Snippet } from 'svelte';
  import { releasePointerFocus } from '../../focus';

  interface Props {
    title: string;
    count: number;
    children: Snippet;
  }

  let { title, count, children }: Props = $props();

  let open = $state(false);
  const uid = $props.id();
</script>

<div>
  <h3 class="text-ink-soft font-semibold">
    <button
      type="button"
      class="disclosure"
      aria-expanded={open}
      aria-controls="{uid}-list"
      onclick={(event) => {
        releasePointerFocus(event);
        open = !open;
      }}
    >
      <CaretRightIcon class="disclosure-caret" size={14} weight="bold" aria-hidden="true" />
      {`${title} (${count})`}
    </button>
  </h3>
  {#if open}
    <div id="{uid}-list" class="restore-scroll scroller" role="region" aria-label={title}>
      {@render children()}
    </div>
  {/if}
</div>

<style>
  .disclosure {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    min-height: 2rem;
    border-radius: var(--radius-row);
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .disclosure:hover {
    color: var(--color-ink);
  }

  .disclosure :global(.disclosure-caret) {
    flex: none;
  }

  .disclosure[aria-expanded='true'] :global(.disclosure-caret) {
    rotate: 90deg;
  }

  @media (prefers-reduced-motion: no-preference) {
    .disclosure :global(.disclosure-caret) {
      transition: rotate var(--duration-hover) var(--ease-glide);
    }
  }

  /* About seven rows, then it scrolls. */
  .restore-scroll {
    max-height: 21rem;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
</style>
