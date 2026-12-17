<!-- A notice over the app: what went wrong, until it is dismissed or over. -->
<script lang="ts">
  import CheckCircleIcon from 'phosphor-svelte/lib/CheckCircleIcon';
  import WarningCircleIcon from 'phosphor-svelte/lib/WarningCircleIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { escapeCloses } from '../dismissed.svelte';
  import IconButton from './ui/IconButton.svelte';

  interface Props {
    message: string;
    /** A confirmation, not a failure. */
    info?: boolean;
    ondismiss: () => void;
  }

  let { message, info = false, ondismiss }: Props = $props();
</script>

<div class="toast" data-info={info ? '' : undefined} {@attach escapeCloses(ondismiss)}>
  <div class="toast-message" role={info ? 'status' : 'alert'}>
    {#if info}
      <CheckCircleIcon size={20} weight="fill" aria-hidden="true" />
    {:else}
      <WarningCircleIcon size={20} weight="fill" aria-hidden="true" />
    {/if}
    <p>{message}</p>
  </div>
  <IconButton label="Dismiss" size="sm" onclick={() => ondismiss()}>
    <XIcon size={16} aria-hidden="true" />
  </IconButton>
</div>
