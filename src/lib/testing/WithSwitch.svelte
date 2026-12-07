<!-- Draws a component under the real provider of the web playback switch. -->
<script lang="ts">
  import type { Component } from 'svelte';
  import { provideSwitchedOff } from '../playback';

  interface Own {
    off: boolean;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    component: Component<any>;
    props: Record<string, unknown>;
  }

  let { off, component: Child, props }: Own = $props();
  provideSwitchedOff(() => off);
</script>

<Child {...props} />
