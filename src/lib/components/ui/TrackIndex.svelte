<!--
  The `#` cell of a track row: its number, a play sign while the row is hovered or
  holds the focus, and bars while it is the current song. The row marks itself
  with `data-track-row`, and its own play button does the playing.
-->
<script lang="ts">
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import PlayingBars from './PlayingBars.svelte';

  interface Props {
    number: string;
    /** `undefined` for a song that is not the current one. */
    current?: 'playing' | 'paused';
    /** A song that cannot be played gets no play sign. */
    playable?: boolean;
  }

  let { number, current, playable = true }: Props = $props();
</script>

<span class="track-index" data-current={current} data-playable={playable || undefined}>
  {#if current}
    <PlayingBars paused={current === 'paused'} />
  {:else}
    <span class="track-index-number">{number}</span>
  {/if}
  {#if playable}
    <span class="track-index-play">
      <PlayIcon size={14} weight="fill" aria-hidden="true" />
    </span>
  {/if}
</span>
