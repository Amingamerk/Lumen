// Shared state and command/catalog recording helpers for fakeBridge domain slices.

export function createFakeContext() {
  const ctx = {
    calls: [] as string[],
    commands: [] as unknown[][],
    failCommands: null as string | null,
    failCatalog: null as string | null,
    beforeReply: null as ((name: string) => Promise<void> | undefined) | null,
    /** Records a command. Like Rust, it answers only through events. */
    async command(name: string, ...args: unknown[]): Promise<void> {
      ctx.commands.push([name, ...args]);
      if (ctx.failCommands) throw ctx.failCommands;
      await ctx.beforeReply?.(name);
    },
    catalogCall(name: string) {
      ctx.calls.push(name);
      if (ctx.failCatalog) throw ctx.failCatalog;
    },
  };
  return ctx;
}

export type FakeContext = ReturnType<typeof createFakeContext>;

/**
 * Attaches a domain part's properties onto `target` while keeping data fields
 * two-way synced with `part` and preserving live getters.
 */
export function attachPart<T extends object, P extends object>(target: T, part: P): T & P {
  for (const [key, desc] of Object.entries(Object.getOwnPropertyDescriptors(part))) {
    if ('value' in desc) {
      Object.defineProperty(target, key, {
        enumerable: true,
        configurable: true,
        get: () => (part as Record<string, unknown>)[key],
        set: (value: unknown) => {
          (part as Record<string, unknown>)[key] = value;
        },
      });
    } else {
      Object.defineProperty(target, key, desc);
    }
  }
  return target as T & P;
}
