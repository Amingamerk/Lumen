import type { Snippet } from 'svelte';
import type { SVGAttributes } from 'svelte/elements';

/** What every icon takes besides its weight. */
export interface IconProps extends Omit<SVGAttributes<SVGSVGElement>, 'color' | 'children'> {
  color?: string;
  size?: number | string;
  mirrored?: boolean;
  children?: Snippet;
}
