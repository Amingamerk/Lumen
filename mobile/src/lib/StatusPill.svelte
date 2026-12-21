<script lang="ts">
  import type { GateStatus } from './types';

  let { status }: { status: GateStatus } = $props();

  const LABELS: Record<GateStatus, string> = {
    active: 'Active',
    cooling_down: 'Cooling down',
    paused: 'Paused',
    expired: 'Expired',
  };
  const GLYPHS: Record<GateStatus, string> = {
    active: '●',
    cooling_down: '◐',
    paused: '❚❚',
    expired: '✕',
  };
</script>

<span class="pill pill-{status}"><span aria-hidden="true">{GLYPHS[status]}</span>{LABELS[status]}</span>
