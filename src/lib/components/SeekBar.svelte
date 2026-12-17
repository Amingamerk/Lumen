<!-- Where the track is. A drag stays here until it is let go; then Rust seeks. -->
<script lang="ts">
  import { formatDuration } from '../format';

  interface Props {
    positionMs: number;
    durationMs: number;
    disabled: boolean;
    /** Changing this clears an in-progress drag without remounting the slider. */
    resetKey?: unknown;
    onseek: (positionMs: number) => Promise<unknown>;
  }

  let { positionMs, durationMs, disabled, resetKey, onseek }: Props = $props();

  /** Where the thumb is being held, which ticks must not move. */
  let draft = $state.raw<number | null>(null);
  let lastResetKey: unknown = undefined;

  $effect(() => {
    if (resetKey !== lastResetKey) {
      lastResetKey = resetKey;
      draft = null;
    }
  });

  const shown = $derived(draft ?? positionMs);
  /** How much of the bar is lit. */
  const fill = $derived(durationMs > 0 ? Math.max(0, Math.min(100, (shown / durationMs) * 100)) : 0);

  async function release(target: number) {
    draft = target;
    try {
      await onseek(target);
    } catch {
      // Caller owns reporting the error; just release the thumb below.
    } finally {
      // A drag begun meanwhile keeps its own place.
      if (draft === target) draft = null;
    }
  }
</script>

<div class="seek">
  <span>{formatDuration(shown)}</span>
  <input
    type="range"
    class="slider"
    style:--fill="{fill}%"
    aria-label="Seek"
    aria-valuetext="{formatDuration(shown)} of {formatDuration(durationMs)}"
    min="0"
    max={durationMs}
    step="1000"
    value={shown}
    {disabled}
    oninput={(event) => (draft = event.currentTarget.valueAsNumber)}
    onchange={(event) => void release(event.currentTarget.valueAsNumber)}
    onpointercancel={() => (draft = null)}
    onblur={() => (draft = null)}
  />
  <span>{formatDuration(durationMs)}</span>
</div>
