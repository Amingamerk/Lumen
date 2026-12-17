<script lang="ts">
  import SpeakerHighIcon from 'phosphor-svelte/lib/SpeakerHighIcon';
  import SpeakerLowIcon from 'phosphor-svelte/lib/SpeakerLowIcon';
  import SpeakerXIcon from 'phosphor-svelte/lib/SpeakerXIcon';
  import { latestOnly } from '../latest';
  import IconButton from './ui/IconButton.svelte';
  import Tooltip from './ui/Tooltip.svelte';

  interface Props {
    volume: number;
    disabled: boolean;
    onvolume: (volume: number) => Promise<unknown>;
  }

  let { volume, disabled, onvolume }: Props = $props();

  /** Where the thumb is until Rust has caught up with it. */
  let draft = $state.raw<number | null>(null);
  let lastNonZero = $state.raw(50);

  const shown = $derived(draft ?? volume);
  const muted = $derived(shown === 0);

  $effect(() => {
    if (shown > 0) lastNonZero = shown;
  });

  // One call in flight: a drag must not flood Rust.
  const send = latestOnly(async (value: number) => {
    await onvolume(value);
  });

  async function change(value: number) {
    draft = value;
    try {
      await send(value);
    } catch {
      // Caller owns reporting the error; just release the thumb below.
    } finally {
      if (draft === value) draft = null;
    }
  }

  function toggleMute() {
    void change(muted ? lastNonZero : 0);
  }
</script>

<div class="volume">
  <Tooltip label={muted ? 'Unmute' : 'Mute'} side="top">
    <IconButton
      label={muted ? 'Unmute' : 'Mute'}
      size="sm"
      {disabled}
      aria-pressed={muted}
      onclick={toggleMute}
    >
      {#if muted}
        <SpeakerXIcon size={20} aria-hidden="true" />
      {:else if shown <= 50}
        <SpeakerLowIcon size={20} aria-hidden="true" />
      {:else}
        <SpeakerHighIcon size={20} aria-hidden="true" />
      {/if}
    </IconButton>
  </Tooltip>
  <input
    type="range"
    class="slider"
    style:--fill="{shown}%"
    aria-label="Volume"
    aria-valuetext="{shown}%"
    min="0"
    max="100"
    value={shown}
    {disabled}
    oninput={(event) => void change(event.currentTarget.valueAsNumber)}
  />
</div>
