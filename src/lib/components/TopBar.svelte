<!--
  The main view's top bar: back and forward, the search field, which works from
  every page, and Settings, which toggles back when pressed on Settings. The main frame holds it and tints it.
-->
<script lang="ts">
  import EyeSlashIcon from 'phosphor-svelte/lib/EyeSlashIcon';
  import { releasePointerFocus } from '../focus';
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
</script>

<div class="topbar-row" data-titlebar>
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
        aria-current={inSettings ? 'page' : undefined}
        onclick={onsettings}
      >
        <ChromeIcon name="gear" />
      </IconButton>
    </Tooltip>
  </div>
</div>
