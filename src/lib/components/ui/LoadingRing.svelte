<!--
  A ring around the play button that shows how far a loading song has come. The
  stages are Rust's; CSS moves the ring between them. Nothing is drawn while no
  song loads.
-->
<script lang="ts">
  import { onDestroy, untrack, type Snippet } from 'svelte';
  import type { LoadingStage, PlaybackStatus } from '../../ipc';

  interface Props {
    status: PlaybackStatus;
    stage: LoadingStage | null | undefined;
    /** The Queue entry that loads: another one starts the ring over. */
    entry: number | undefined;
    /** The button. */
    children: Snippet;
  }

  let { status, stage, entry, children }: Props = $props();

  interface Ring {
    /** Grows when the ring starts over. */
    run: number;
    entry: number | undefined;
    step: LoadingStage['stage'] | 'done';
    /** How full it is to become, in percent. */
    target: number;
    /** How long it takes to get there. */
    ms: number;
  }

  const TARGETS = { resolving: 55, waiting: 75, opening: 90 };
  /** How long a stage that nobody can time takes to draw. */
  const SWEEP_MS = { resolving: 6000, opening: 1500 };
  /** How long a full ring stays while it fades. */
  const LEAVE_MS = 600;

  let ring = $state.raw<Ring | null>(null);
  let leaving: ReturnType<typeof setTimeout> | undefined;

  function follow(now: LoadingStage | null | undefined, playing: boolean, key?: number) {
    if (!now) {
      if (ring && playing) {
        if (ring.step === 'done') return;
        ring = { ...ring, step: 'done', target: 100, ms: 200 };
        leaving = setTimeout(() => (ring = null), LEAVE_MS);
      } else {
        clearTimeout(leaving);
        ring = null;
      }
      return;
    }
    clearTimeout(leaving);
    const target = TARGETS[now.stage];
    const over = !ring || ring.step === 'done' || ring.entry !== key || target < ring.target;
    const ms =
      now.stage === 'waiting'
        ? Math.min(Math.max(now.readyAtMs - Date.now(), 300), 60_000)
        : SWEEP_MS[now.stage];
    const run = (ring?.run ?? 0) + (over ? 1 : 0);
    ring = { run, entry: key, step: now.stage, target, ms };
  }

  $effect(() => {
    const [now, playing, key] = [stage, status === 'playing', entry];
    untrack(() => follow(now, playing, key));
  });

  onDestroy(() => clearTimeout(leaving));
</script>

<span class="loading-ring">
  {@render children()}
  {#if ring}
    {#key ring.run}
      <svg
        class={['loading-ring-track', ring.step === 'done' && 'is-done']}
        viewBox="0 0 42 42"
        role="progressbar"
        aria-label="Loading song"
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={ring.target}
        data-stage={ring.step}
      >
        <circle class="loading-ring-rail" cx="21" cy="21" r="19.5" />
        <circle
          class="loading-ring-fill"
          cx="21"
          cy="21"
          r="19.5"
          pathLength="100"
          style:--ring-offset={100 - ring.target}
          style:--ring-ms="{ring.ms}ms"
        />
      </svg>
    {/key}
    <!-- The one thing that keeps moving, while nothing says how long it takes. -->
    {#if ring.step === 'resolving'}
      <svg class="loading-ring-head" viewBox="0 0 42 42" aria-hidden="true">
        <circle cx="21" cy="21" r="19.5" pathLength="100" />
      </svg>
    {/if}
  {/if}
</span>
