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
  }: IconProps & { weight: 'bold' } = $props();

  const weight = $derived(pickWeight('DotsThreeIcon', ['bold'], asked));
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
  {#if weight === 'bold'}
    <path d="M144,128a16,16,0,1,1-16-16A16,16,0,0,1,144,128ZM60,112a16,16,0,1,0,16,16A16,16,0,0,0,60,112Zm136,0a16,16,0,1,0,16,16A16,16,0,0,0,196,112Z"/>
  {/if}
</svg>
