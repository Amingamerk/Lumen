<script lang="ts">
  import { toast } from './toast.svelte';
</script>

<div class="toast-region" role="status" aria-live="polite">
  {#if toast.message}
    <div class="toast" class:toast-error={toast.kind === 'error'}>{toast.message}</div>
  {/if}
</div>
