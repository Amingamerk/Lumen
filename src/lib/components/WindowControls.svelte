<!--
  The borderless window's caption buttons, at its top right above every view,
  and its drag areas: a press on a `data-titlebar` element moves the window, a
  double press maximizes it. `data-titlebar="self"` leaves the children alone.
-->
<script lang="ts">
  import { releasePointerFocus } from '../focus';
  import type { WindowControlsStore } from '../stores/windowControls.svelte';
  import Tooltip from './ui/Tooltip.svelte';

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

<!-- Windows 11's 10 px glyphs; 1 px lines sit on half coordinates, so they stay sharp. -->
{#snippet glyph(path: string)}
  <svg
    width="10"
    height="10"
    viewBox="0 0 10 10"
    fill="none"
    stroke="currentColor"
    stroke-width="1"
    shape-rendering="geometricPrecision"
    aria-hidden="true"
  >
    <path d={path} />
  </svg>
{/snippet}

<div class="window-controls" role="group" aria-label="Window">
  <Tooltip label="Minimize">
    <button
      type="button"
      class="caption-btn"
      aria-label="Minimize"
      onclick={press(() => controls.minimize())}
    >
      {@render glyph('M0 5.5H10')}
    </button>
  </Tooltip>
  <Tooltip label={controls.maximized ? 'Restore' : 'Maximize'}>
    <button
      type="button"
      class="caption-btn"
      aria-label={controls.maximized ? 'Restore' : 'Maximize'}
      onclick={press(() => controls.toggleMaximize())}
    >
      {@render glyph(
        controls.maximized
          ? 'M.5 2.5H7.5V9.5H.5ZM2.5 2.5V.5H9.5V7.5H7.5'
          : 'M.5 .5H9.5V9.5H.5Z',
      )}
    </button>
  </Tooltip>
  <Tooltip label="Close">
    <button
      type="button"
      class="caption-btn caption-close"
      aria-label="Close"
      onclick={press(() => controls.close())}
    >
      {@render glyph('M.5 .5L9.5 9.5M9.5 .5L.5 9.5')}
    </button>
  </Tooltip>
</div>
