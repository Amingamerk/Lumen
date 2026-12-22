<!-- The box that narrows a list's songs by title, artist or album. -->
<script lang="ts">
  import ChromeIcon from './ui/ChromeIcon.svelte';
  import type { ListFilter } from '../stores/listFilter.svelte';

  /** From this many songs on there is a box: fewer are seen at a glance. */
  const FILTER_FROM = 8;

  interface Props {
    filter: ListFilter;
    /** How many songs the whole list has. */
    count: number;
    label: string;
    name: string;
  }

  let { filter, count, label, name }: Props = $props();

  function clearOnEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !filter.typed) return;
    event.preventDefault();
    filter.typed = '';
  }

  /** A box that is taken away gets no blur. */
  const forgetFocus = () => () => {
    filter.focused = false;
  };
</script>

{#if count >= FILTER_FROM || filter.typed || filter.focused}
  <div class="find">
    {#if filter.hits}
      <span class="text-ink-faint text-meta" aria-hidden="true">{filter.hits}</span>
    {/if}
    <ChromeIcon name="searchSmall" />
    <input
      bind:value={filter.typed}
      class="library-search find-box"
      type="search"
      {name}
      aria-label={label}
      placeholder="Title, artist or album…"
      autocomplete="off"
      spellcheck="false"
      onkeydown={clearOnEscape}
      onfocus={() => (filter.focused = true)}
      onblur={() => (filter.focused = false)}
      {@attach forgetFocus}
    />
    <p class="sr-only" role="status" data-testid="found-spoken">{filter.spoken}</p>
  </div>
{/if}

<style>
  /* At the far end of its row; on a line of its own where the row wraps. */
  .find {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-inline-start: auto;
    color: var(--color-ink-faint);
  }

  .find-box {
    flex: none;
    width: 220px;
    height: 32px;
  }
</style>
