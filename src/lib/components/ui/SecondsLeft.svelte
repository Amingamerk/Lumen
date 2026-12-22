<!--
  The seconds left of the wait for a loading song's stream to work, counted down
  to the time Rust said it ends. Keep it outside any live region, so that no
  screen reader says each second.
-->
<script lang="ts">
  import type { LoadingStage, PlaybackStatus } from '../../ipc';

  interface Props {
    status: PlaybackStatus;
    stage: LoadingStage | null | undefined;
    class?: string;
  }

  let { status, stage, class: extra }: Props = $props();

  const readyAtMs = $derived(
    status === 'loading' && stage?.stage === 'waiting' ? stage.readyAtMs : null,
  );
  let seconds = $state(0);

  $effect(() => {
    const until = readyAtMs;
    if (until === null) return;
    let timer: ReturnType<typeof setTimeout>;
    const count = () => {
      const left = until - Date.now();
      // Never read here: the effect must not run again for its own writes.
      const next = Math.max(Math.ceil(left / 1000), 0);
      seconds = next;
      // Woken as the number next changes.
      if (next > 0) timer = setTimeout(count, left - (next - 1) * 1000);
    };
    count();
    return () => {
      clearTimeout(timer);
      seconds = 0;
    };
  });
</script>

{#if seconds > 0}
  <span class={['flex-none text-[12px] tabular-nums text-ink-soft', extra]}>{seconds} s</span>
{/if}
