/**
 * The weight an icon draws. An icon only holds the weights listed for it in
 * scripts/generate-icons.mjs; asking for another one throws in dev and tests,
 * and draws the first listed one in a release build, never an empty icon.
 */
export function pickWeight<W extends string>(icon: string, shipped: readonly [W, ...W[]], asked: string = 'regular'): W {
  if ((shipped as readonly string[]).includes(asked)) return asked as W;
  const message = `${icon} does not ship the "${asked}" weight: add it in scripts/generate-icons.mjs`;
  if (import.meta.env.DEV) throw new Error(message);
  console.error(message);
  return shipped[0];
}
