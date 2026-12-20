<!--
  The main view's top bar: back and forward, the search field, which works from
  every page, and Settings. The main frame holds it and tints it.
-->
<script lang="ts">
  import CaretLeftIcon from 'phosphor-svelte/lib/CaretLeftIcon';
  import CaretRightIcon from 'phosphor-svelte/lib/CaretRightIcon';
  import GearSixIcon from 'phosphor-svelte/lib/GearSixIcon';
  import MagnifyingGlassIcon from 'phosphor-svelte/lib/MagnifyingGlassIcon';
  import IconButton from './ui/IconButton.svelte';
  import Tooltip from './ui/Tooltip.svelte';

  interface Props {
    canGoBack: boolean;
    canGoForward: boolean;
    onback: () => void;
    onforward: () => void;
    /** What the search field shows. */
    query: string;
    /** Called with every change of the field. */
    ontype: (value: string) => void;
    /** Enter in the field. */
    onsubmit: () => void;
    /** Whether Settings is on show. */
    inSettings: boolean;
    onsettings: () => void;
  }

  let {
    canGoBack,
    canGoForward,
    onback,
    onforward,
    query,
    ontype,
    onsubmit,
    inSettings,
    onsettings,
  }: Props = $props();

  let box: HTMLInputElement;

  /** Puts the keyboard in the search field, with what it holds selected. */
  export function focusSearch() {
    box.focus();
    box.select();
  }
</script>

<div class="topbar-row" data-titlebar>
  <div class="flex gap-2">
    <Tooltip label="Back (Alt+Left)">
      <IconButton label="Go back" variant="raised" aria-disabled={!canGoBack} onclick={onback}>
        <CaretLeftIcon size={16} weight="bold" aria-hidden="true" />
      </IconButton>
    </Tooltip>
    <Tooltip label="Forward (Alt+Right)">
      <IconButton
        label="Go forward"
        variant="raised"
        aria-disabled={!canGoForward}
        onclick={onforward}
      >
        <CaretRightIcon size={16} weight="bold" aria-hidden="true" />
      </IconButton>
    </Tooltip>
  </div>

  <form
    class="search-field"
    role="search"
    onsubmit={(event) => {
      event.preventDefault();
      onsubmit();
    }}
  >
    <MagnifyingGlassIcon size={20} aria-hidden="true" />
    <input
      bind:this={box}
      type="search"
      name="query"
      aria-label="Search for songs"
      aria-keyshortcuts="Control+F"
      placeholder="Search for songs, then press Enter…"
      autocomplete="off"
      spellcheck="false"
      enterkeyhint="search"
      value={query}
      oninput={(event) => ontype(event.currentTarget.value)}
    />
  </form>

  <div class="flex justify-end">
    <Tooltip label="Settings">
      <IconButton
        label="Settings"
        variant="raised"
        aria-current={inSettings ? 'page' : undefined}
        onclick={onsettings}
      >
        <GearSixIcon size={18} weight={inSettings ? 'fill' : 'regular'} aria-hidden="true" />
      </IconButton>
    </Tooltip>
  </div>
</div>
