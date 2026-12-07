<!--
  The edge of a side panel: drag it, or focus it and use the arrows, Home and End.
  A double click goes back to the starting width. The new width is kept once the
  drag or the key press is over.
-->
<script lang="ts">
  import { PANEL_LIMITS, type PanelSide } from '../stores/panels.svelte';

  interface Props {
    side: PanelSide;
    label: string;
    width: number;
    onresize: (width: number) => void;
    oncommit: () => void;
  }

  let { side, label, width, onresize, oncommit }: Props = $props();

  const STEP = 16;
  const limits = $derived(PANEL_LIMITS[side]);
  /** Dragging right widens the left panel and narrows the right one. */
  const grows = $derived(side === 'left' ? 1 : -1);
  let drag: { x: number; width: number } | null = null;
  let keyed = false;

  function down(event: PointerEvent) {
    if (event.button !== 0) return;
    // Keeps the drag from selecting text.
    event.preventDefault();
    // jsdom has no pointer capture.
    (event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId);
    drag = { x: event.clientX, width };
  }

  function move(event: PointerEvent) {
    if (drag) onresize(drag.width + grows * (event.clientX - drag.x));
  }

  function up() {
    if (!drag) return;
    drag = null;
    oncommit();
  }

  function keydown(event: KeyboardEvent) {
    if (event.ctrlKey || event.altKey || event.shiftKey) return;
    const next = {
      ArrowLeft: width - grows * STEP,
      ArrowRight: width + grows * STEP,
      Home: limits.min,
      End: limits.max,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    keyed = true;
    onresize(next);
  }

  function keyup() {
    if (!keyed) return;
    keyed = false;
    oncommit();
  }
</script>

<!-- A focusable separator is a control in ARIA; the checker does not know that. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="resizer"
  data-side={side}
  role="separator"
  tabindex="0"
  aria-orientation="vertical"
  aria-label={label}
  aria-valuenow={width}
  aria-valuemin={limits.min}
  aria-valuemax={limits.max}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onlostpointercapture={up}
  onkeydown={keydown}
  onkeyup={keyup}
  onblur={keyup}
  ondblclick={() => {
    onresize(limits.default);
    oncommit();
  }}
></div>
