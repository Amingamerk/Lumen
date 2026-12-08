<script lang="ts">
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { escapeCloses, gateCause, useDismissals } from '../dismissed.svelte';
  import { formatDateTime, formatTotalDuration } from '../format';
  import type { GateView, PauseReason, SessionCheck } from '../ipc';
  import IconButton from './ui/IconButton.svelte';

  interface Props {
    service?: 'YouTube Music' | 'SoundCloud';
    gate: GateView | undefined;
    check: SessionCheck | undefined;
    onresume: () => void;
    /** Whether it can be closed. Settings keeps it: it is the account's state there. */
    closable?: boolean;
  }

  let { service = 'YouTube Music', gate, check, onresume, closable = false }: Props = $props();

  const dismissals = useDismissals();
  const key = $derived(`gate:${service}`);
  const cause = $derived(gateCause(gate, check));
  const closed = $derived(closable && cause !== null && dismissals.has(key, cause));
  const close = () => cause && dismissals.close(key, cause);

  const short = $derived(service === 'YouTube Music' ? 'YouTube' : service);
  const paused: Record<PauseReason, string> = $derived({
    botCheck: `${service} asked for a bot check, so Lumen paused it.`,
    repeatedFailures: `Three ${service} requests failed in a row, so Lumen paused it.`,
    stateUnreadable: `Lumen could not read its saved ${short} pause, so it paused to be safe.`,
    stateUnwritable: `Lumen could not save its ${short} pause, so it paused to be safe.`,
    expiryUnsaved: `Lumen could not save that the session expired, so it paused ${service}.`,
  });

  const PROBLEMS: Partial<Record<SessionCheck, string>> = {
    offline: 'Could not reach YouTube Music. Check your internet connection.',
    unexpected: 'YouTube Music gave an unexpected answer. Three failures in a row pause it.',
  };

  /** The wait as it is when the status arrives; Rust says when it is over. */
  function waiting(untilMs: number): string {
    const end = new Date(untilMs);
    if (Number.isNaN(end.getTime())) return 'The end of the wait is too far off to show.';
    const left = formatTotalDuration(untilMs - Date.now());
    // The date too: a long cool-down can end days from now.
    return `Waiting about ${left}, until ${formatDateTime(untilMs)}.`;
  }

  const problem = $derived(check && PROBLEMS[check]);
</script>

{#snippet closeButton()}
  {#if closable}
    <IconButton
      label="Dismiss the {service} notice"
      size="sm"
      class="float-right -mt-1 -mr-1 ml-2"
      onclick={close}
    >
      <XIcon size={16} aria-hidden="true" />
    </IconButton>
  {/if}
{/snippet}

<!-- Always there, so a notice that appears is announced. -->
<div aria-live="polite">
  {#if gate?.state === 'paused' && !closed}
    <div class="gate-notice" data-blocked {@attach closable && escapeCloses(close)}>
      {@render closeButton()}
      <p>{paused[gate.reason]}</p>
      <p>Check your account in a browser first, then resume.</p>
      <button type="button" class="chip" onclick={onresume}>Resume</button>
    </div>
  {:else if gate?.state === 'coolingDown' && !closed}
    <div class="gate-notice" data-blocked {@attach closable && escapeCloses(close)}>
      {@render closeButton()}
      <p>{service} asked Lumen to slow down.</p>
      <p>{waiting(gate.untilMs)}</p>
    </div>
  {:else if !closed && problem}
    <div class="gate-notice" {@attach closable && escapeCloses(close)}>
      {@render closeButton()}
      <p>{problem}</p>
    </div>
  {/if}
</div>
