<!--
  The window's top bar: the logo with back and forward beside it, the search field, which works from
  every page, and Settings, which toggles back when pressed on Settings. The app
  shell holds it across the full width, so it looks and sits the same on every
  page, with the panels open or shut.
-->
<script lang="ts">
  import EyeSlashIcon from 'phosphor-svelte/lib/EyeSlashIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { releasePointerFocus } from '../focus';
  import BrandMark from './BrandMark.svelte';
  import ChromeIcon from './ui/ChromeIcon.svelte';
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
    /** Whether session-only private listening mode is active. */
    privateSession?: boolean;
    /** Ends private session when the indicator pill is clicked. */
    onendprivate?: () => void;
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
    privateSession = false,
    onendprivate,
  }: Props = $props();

  let box: HTMLInputElement;

  /** Puts the keyboard in the search field, with what it holds selected. */
  export function focusSearch() {
    box.focus();
    box.select();
  }

  /** Empties the field and keeps the keyboard in it, ready for the next word. */
  function clear() {
    ontype('');
    box.focus();
  }
</script>

<div class="topbar-row" data-titlebar>
  <div class="flex items-center gap-3">
    <BrandMark />
    <div class="flex items-center gap-2">
      <Tooltip label="Back (Alt+Left)">
        <IconButton label="Go back" variant="raised" aria-disabled={!canGoBack} onclick={onback}>
          <ChromeIcon name="back" />
        </IconButton>
      </Tooltip>
      <Tooltip label="Forward (Alt+Right)">
        <IconButton
          label="Go forward"
          variant="raised"
          aria-disabled={!canGoForward}
          onclick={onforward}
        >
          <ChromeIcon name="forward" />
        </IconButton>
      </Tooltip>
    </div>
  </div>

  <form
    class="search-field"
    role="search"
    onsubmit={(event) => {
      event.preventDefault();
      onsubmit();
    }}
  >
    <ChromeIcon name="search" />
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
    {#if query}
      <button type="button" class="search-clear" aria-label="Clear search" onclick={clear}>
        <XIcon size={14} weight="bold" aria-hidden="true" />
      </button>
    {:else}
      <kbd class="search-hint" aria-hidden="true">Ctrl&nbsp;F</kbd>
    {/if}
  </form>

  <div class="flex items-center justify-end gap-3">
    {#if privateSession}
      <Tooltip label="Private session active - play history paused. Click to turn off">
        <button
          type="button"
          class="sleep-pill"
          aria-label="Private session active. Click to turn off"
          onclick={(event) => {
            releasePointerFocus(event);
            onendprivate?.();
          }}
        >
          <EyeSlashIcon size={15} weight="fill" aria-hidden="true" />
          <span>Private</span>
        </button>
      </Tooltip>
    {/if}
    <Tooltip label="Settings">
      <IconButton
        label="Settings"
        variant="raised"
        class="topbar-gear"
        aria-current={inSettings ? 'page' : undefined}
        onclick={onsettings}
      >
        <ChromeIcon name="gear" />
      </IconButton>
    </Tooltip>
    <span class="topbar-rule" aria-hidden="true"></span>
  </div>
</div>
