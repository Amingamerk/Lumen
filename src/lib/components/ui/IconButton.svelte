<!--
  A round button that is only an icon. A mouse click drops its focus, so Space
  stays play/pause. With `aria-disabled` it keeps the focus but does nothing.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import { releasePointerFocus } from '../../focus';

  interface Props extends HTMLButtonAttributes {
    /** What the button does, said to a screen reader. */
    label: string;
    /** `accent` is the round play button. */
    variant?: 'plain' | 'raised' | 'accent';
    /** 28, 32 or 48 px. */
    size?: 'sm' | 'md' | 'lg';
    /** The icon, hidden from screen readers. */
    children: Snippet;
  }

  let {
    label,
    variant = 'plain',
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
  class={['icon-btn', `icon-btn-${variant}`, `icon-btn-${size}`, className]}
  aria-label={label}
  onclick={(event) => {
    releasePointerFocus(event);
    const off = rest['aria-disabled'];
    if (off !== true && off !== 'true') onclick?.(event);
  }}
>
  {@render children()}
</button>
