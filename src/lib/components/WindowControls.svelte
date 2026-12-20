<!--
  The borderless window's caption buttons, at its top right above every view,
  and its drag areas: a press on a `data-titlebar` element moves the window, a
  double press maximizes it. `data-titlebar="self"` leaves the children alone.
-->
<script lang="ts">
  import CopyIcon from 'phosphor-svelte/lib/CopyIcon';
  import MinusIcon from 'phosphor-svelte/lib/MinusIcon';
  import SquareIcon from 'phosphor-svelte/lib/SquareIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { releasePointerFocus } from '../focus';
  import type { WindowControlsStore } from '../stores/windowControls.svelte';

  let { controls }: { controls: WindowControlsStore } = $props();

  /** What a press belongs to instead of the window. */
  const CONTROLS = 'button, a, input, select, textarea, label, form, [role="slider"]';

  function onmousedown(event: MouseEvent) {
    if (event.button !== 0 || !(event.target instanceof Element)) return;
    const area = event.target.closest('[data-titlebar]');
    if (!area || event.target.closest(CONTROLS)) return;
    if (area.getAttribute('data-titlebar') === 'self' && area !== event.target) return;
    event.preventDefault();
    void (event.detail === 2 ? controls.toggleMaximize() : controls.drag());
  }

  function press(action: () => Promise<void>) {
    return (event: MouseEvent) => {
      releasePointerFocus(event);
      void action();
    };
  }
</script>

<svelte:window {onmousedown} />

<div class="window-controls" role="group" aria-label="Window">
  <button
    type="button"
    class="caption-btn"
    aria-label="Minimize"
    onclick={press(() => controls.minimize())}
  >
    <MinusIcon size={14} aria-hidden="true" />
  </button>
  <button
    type="button"
    class="caption-btn"
    aria-label={controls.maximized ? 'Restore' : 'Maximize'}
    onclick={press(() => controls.toggleMaximize())}
  >
    {#if controls.maximized}
      <CopyIcon size={14} aria-hidden="true" />
    {:else}
      <SquareIcon size={13} aria-hidden="true" />
    {/if}
  </button>
  <button
    type="button"
    class="caption-btn caption-close"
    aria-label="Close"
    onclick={press(() => controls.close())}
  >
    <XIcon size={14} aria-hidden="true" />
  </button>
</div>
