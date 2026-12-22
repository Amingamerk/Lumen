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
  }: IconProps & { weight?: 'regular' | 'fill' } = $props();

  const weight = $derived(pickWeight('QueueIcon', ['regular', 'fill'], asked));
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
  {#if weight === 'regular'}
    <path d="M32,64a8,8,0,0,1,8-8H216a8,8,0,0,1,0,16H40A8,8,0,0,1,32,64Zm104,56H40a8,8,0,0,0,0,16h96a8,8,0,0,0,0-16Zm0,64H40a8,8,0,0,0,0,16h96a8,8,0,0,0,0-16Zm112-24a8,8,0,0,1-3.76,6.78l-64,40A8,8,0,0,1,168,200V120a8,8,0,0,1,12.24-6.78l64,40A8,8,0,0,1,248,160Zm-23.09,0L184,134.43v51.14Z"/>
  {:else if weight === 'fill'}
    <path d="M208,32H48A16,16,0,0,0,32,48V208a16,16,0,0,0,16,16H208a16,16,0,0,0,16-16V48A16,16,0,0,0,208,32ZM64,72H192a8,8,0,0,1,0,16H64a8,8,0,0,1,0-16Zm40,112H64a8,8,0,0,1,0-16h40a8,8,0,0,1,0,16Zm0-48H64a8,8,0,0,1,0-16h40a8,8,0,0,1,0,16Zm92.44,22.66-48,32A8,8,0,0,1,144,192a8,8,0,0,1-8-8V120a8,8,0,0,1,12.44-6.66l48,32a8,8,0,0,1,0,13.32Z"/>
  {/if}
</svg>
