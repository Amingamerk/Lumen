<!--
  The chrome's line icons, each drawn on the pixel grid of its own size: 2 px
  strokes on whole coordinates stay sharp on a 100% screen. Never scale them.
-->
<script lang="ts" module>
  const ICONS = {
    back: [16, 'M10 3L5 8L10 13'],
    forward: [16, 'M6 3L11 8L6 13'],
    search: [20, 'M15 9A6 6 0 1 1 3 9A6 6 0 0 1 15 9M13.5 13.5L17 17'],
    searchSmall: [16, 'M12 7A5 5 0 1 1 2 7A5 5 0 0 1 12 7M10.5 10.5L14 14'],
    gear: [
      20,
      'M8.25 4.26L8.52 1.63H11.48L11.75 4.26L12.82 4.7L14.88 3.04L16.96 5.12L15.3 7.18L15.74 8.25L18.37 8.52V11.48L15.74 11.75L15.3 12.82L16.96 14.88L14.88 16.96L12.82 15.3L11.75 15.74L11.48 18.37H8.52L8.25 15.74L7.18 15.3L5.12 16.96L3.04 14.88L4.7 12.82L4.26 11.75L1.63 11.48V8.52L4.26 8.25L4.7 7.18L3.04 5.12L5.12 3.04L7.18 4.7ZM13 10A3 3 0 1 1 7 10A3 3 0 0 1 13 10',
    ],
    panel: [20, 'M3 4H17V16H3ZM8 4V16'],
    sort: [16, 'M5 13V3M2 6L5 3L8 6M11 3V13M8 10L11 13L14 10'],
    clock: [16, 'M14 8A6 6 0 1 1 2 8A6 6 0 0 1 14 8M8 5V8H11'],
    plus: [16, 'M8 2V14M2 8H14'],
  } as const;
</script>

<script lang="ts">
  let { name }: { name: keyof typeof ICONS } = $props();

  const size = $derived(ICONS[name][0]);
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 {size} {size}"
  fill="none"
  stroke="currentColor"
  stroke-width="2"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d={ICONS[name][1]} />
</svg>
