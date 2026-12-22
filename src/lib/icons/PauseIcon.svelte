<!-- Made by scripts/generate-icons.mjs from phosphor-svelte (MIT). Do not edit. -->
<script lang="ts">
  import { pickWeight } from './pickWeight';
  import type { IconProps } from './props';

  let {
    weight: asked,
    color = 'currentColor',
    size = '1em',
    mirrored = false,
    children,
    ...attrs
  }: IconProps & { weight: 'fill' } = $props();

  const weight = $derived(pickWeight('PauseIcon', ['fill'], asked));
</script>

<svg
  xmlns="http://www.w3.org/2000/svg"
  role="img"
  width={size}
  height={size}
  fill={color}
  transform={mirrored ? 'scale(-1, 1)' : undefined}
  viewBox="0 0 256 256"
  {...attrs}
>
  {@render children?.()}
  <rect width="256" height="256" fill="none" />
  {#if weight === 'fill'}
    <path d="M216,48V208a16,16,0,0,1-16,16H160a16,16,0,0,1-16-16V48a16,16,0,0,1,16-16h40A16,16,0,0,1,216,48ZM96,32H56A16,16,0,0,0,40,48V208a16,16,0,0,0,16,16H96a16,16,0,0,0,16-16V48A16,16,0,0,0,96,32Z"/>
  {/if}
</svg>
