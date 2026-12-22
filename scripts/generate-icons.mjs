// Writes src/lib/icons/*Icon.svelte from phosphor-svelte, keeping only the weights
// listed here. A phosphor-svelte icon holds all six weights, so none can be left
// out of the bundle.
//
//   node scripts/generate-icons.mjs          write the files
//   node scripts/generate-icons.mjs --check  fail if they differ (part of `pnpm build`)
//
// `pnpm check` fails when an icon is asked for a weight it does not list here.
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const ICONS = {
  ArrowCircleUp: 'fill',
  ArrowDown: 'regular',
  ArrowLeft: 'regular',
  ArrowUp: 'regular',
  ArrowsClockwise: 'regular',
  ArrowsDownUp: 'regular',
  ArrowsInSimple: 'regular',
  ArrowsOut: 'regular',
  ArrowsOutSimple: 'regular',
  Books: 'regular fill duotone',
  Broadcast: 'regular',
  CaretLeft: 'bold',
  CaretRight: 'bold',
  ChartBar: 'duotone',
  Check: 'regular',
  CheckCircle: 'fill',
  ClockCounterClockwise: 'duotone',
  Compass: 'regular fill duotone',
  CornersIn: 'regular',
  CornersOut: 'regular',
  DotsSixVertical: 'bold',
  DotsThree: 'bold',
  DownloadSimple: 'regular duotone',
  EyeSlash: 'regular fill',
  Heart: 'regular fill duotone',
  House: 'regular fill',
  List: 'regular',
  ListChecks: 'regular duotone',
  ListPlus: 'regular',
  MagnifyingGlass: 'duotone',
  Moon: 'regular fill',
  MusicNote: 'regular',
  MusicNotes: 'regular duotone',
  MusicNotesSimple: 'regular',
  Pause: 'fill',
  PencilSimple: 'regular',
  Play: 'regular fill',
  Plus: 'regular',
  Queue: 'regular fill',
  Repeat: 'regular',
  RepeatOnce: 'regular',
  Shuffle: 'regular',
  SidebarSimple: 'regular',
  SignOut: 'regular',
  SkipBack: 'fill',
  SkipForward: 'regular fill',
  SlidersHorizontal: 'regular',
  SpeakerHifi: 'regular',
  SpeakerHigh: 'regular',
  SpeakerLow: 'regular',
  SpeakerX: 'regular',
  Table: 'regular',
  TextAlignLeft: 'regular',
  Trash: 'regular',
  VinylRecord: 'duotone',
  WarningCircle: 'fill',
  X: 'regular bold',
};

// The <svg> tag of the phosphor-svelte icons this script was written against.
// A release that draws it another way stops the script instead of being missed.
const UPSTREAM_SVG = `<svg
  xmlns="http://www.w3.org/2000/svg"
  role="img"
  width={size}
  height={size}
  fill={color}
  transform={mirrored ? "scale(-1, 1)" : undefined}
  viewBox="0 0 256 256"
  {...svgAttr(ctx)}
  {...svgAttr(props)}
>`;

const source = new URL('./lib/', import.meta.resolve('phosphor-svelte/package.json'));
const target = new URL('../src/lib/icons/', import.meta.url);
// Git may check files out with CRLF on Windows.
const read = (url) => readFileSync(url, 'utf8').replaceAll('\r\n', '\n');

function component(name, weights) {
  const upstream = read(new URL(`${name}.svelte`, source));
  if (!upstream.includes(UPSTREAM_SVG)) throw new Error(`${name}: phosphor-svelte changed its <svg> tag`);
  const shapes = new Map(
    [...upstream.matchAll(/\{(?:#if|:else if) weight === "(\w+)"\}\s*((?:<path [^<>]*\/>\s*)+)(?=\{:else)/g)].map(
      (match) => [match[1], match[2].trim()],
    ),
  );
  const branches = weights.map((weight, at) => {
    const shape = shapes.get(weight);
    if (!shape) throw new Error(`${name}: phosphor-svelte has no "${weight}" shape in the expected form`);
    return `  {${at === 0 ? '#if' : ':else if'} weight === '${weight}'}\n    ${shape}\n`;
  });
  const union = weights.map((weight) => `'${weight}'`).join(' | ');
  // Without a regular shape the weight must be named.
  const optional = weights.includes('regular') ? '?' : '';
  return `<!-- Made by scripts/generate-icons.mjs from phosphor-svelte (MIT). Do not edit. -->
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
  }: IconProps & { weight${optional}: ${union} } = $props();

  const weight = $derived(pickWeight('${name}', [${weights.map((weight) => `'${weight}'`).join(', ')}], asked));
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
${branches.join('')}  {/if}
</svg>
`;
}

const files = new Map(
  Object.entries(ICONS).map(([icon, weights]) => [`${icon}Icon.svelte`, component(`${icon}Icon`, weights.split(' '))]),
);
const stale = readdirSync(target).filter((file) => file.endsWith('Icon.svelte') && !files.has(file));

if (process.argv.includes('--check')) {
  const wrong = [...files].filter(([file, text]) => {
    const url = new URL(file, target);
    return !existsSync(url) || read(url) !== text;
  });
  const names = [...wrong.map(([file]) => file), ...stale];
  if (names.length > 0) {
    console.error(`Icons are out of date (run node scripts/generate-icons.mjs):\n${names.join('\n')}`);
    process.exit(1);
  }
  console.log(`icon check: ${files.size} icons match phosphor-svelte`);
} else {
  for (const [file, text] of files) writeFileSync(new URL(file, target), text);
  for (const file of stale) rmSync(new URL(file, target));
  console.log(`wrote ${files.size} icons to ${fileURLToPath(target)}`);
}
