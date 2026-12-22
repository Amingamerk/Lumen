import { describe, expect, it } from 'vitest';
import { PageMemory } from './pageMemory';

/** A memory that keeps each of `entries` as they are left, in the order shown. */
function visited(...entries: number[]): PageMemory {
  const memory = new PageMemory(() => undefined);
  let left = 0;
  for (const next of entries) {
    memory.keep(left, { scroll: left + 1 });
    memory.show(left, next, false);
    left = next;
  }
  return memory;
}

const kept = (memory: PageMemory, ...entries: number[]) =>
  entries.map((entry) => memory.get(entry) !== undefined);

describe('PageMemory', () => {
  it('forgets the places ahead once a new page is opened from an earlier one', () => {
    // 0 → 1 → 2, back to 1 and to 0, then somewhere new.
    const memory = visited(1, 2, 1, 0, 3);

    expect(kept(memory, 0, 1, 2)).toEqual([true, false, false]);
  });

  it('keeps every place while stepping back and forward', () => {
    const memory = visited(1, 2, 1, 0, 1, 2);

    expect(kept(memory, 0, 1, 2)).toEqual([true, true, true]);
  });

  it('keeps the places ahead when a new page still has them ahead', () => {
    // A deleted playlist on show gives way to a new place; forward stays.
    const memory = visited(1, 2, 1);
    memory.keep(1, { scroll: 2 });

    memory.show(1, 3, true);

    expect(kept(memory, 2)).toEqual([true]);
  });
});
