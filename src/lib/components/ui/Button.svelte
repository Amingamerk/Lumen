<!-- A button with a text label. A mouse click drops its focus, so Space stays play/pause. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import { releasePointerFocus } from '../../focus';

  interface Props extends HTMLButtonAttributes {
    /** `primary` is the one accent action of a view. */
    variant?: 'primary' | 'secondary' | 'ghost';
    size?: 'sm' | 'md';
    children: Snippet;
  }

  let {
    variant = 'secondary',
    size = 'md',
    type = 'button',
    class: className,
    onclick,
    children,
    ...rest
  }: Props = $props();
</script>

<button
  {...rest}
  {type}
  class={['btn', `btn-${variant}`, `btn-${size}`, className]}
  onclick={(event) => {
    releasePointerFocus(event);
    onclick?.(event);
  }}
>
  {@render children()}
</button>
