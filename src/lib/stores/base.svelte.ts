import { setFailure } from '../errors';

/** Base for stores that report IPC failures to the app error banner. */
export class FailableStore {
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  protected fail(error: unknown): { error: string; failedAt: number } {
    return setFailure(this, error);
  }

  protected async run(command: () => Promise<unknown>): Promise<void> {
    try {
      await command();
      this.error = null;
    } catch (error) {
      this.fail(error);
    }
  }
}

/**
 * Base for stores that track command failures and slice-read failures
 * separately so clearing one still surfaces the other if it failed more recently.
 */
export class DualFailureStore extends FailableStore {
  #commandFailure: { error: string; failedAt: number } | null = null;
  #sliceFailure: { error: string; failedAt: number } | null = null;

  protected failCommand(error: unknown): void {
    this.#commandFailure = this.fail(error);
  }

  protected failSlice(error: unknown): void {
    this.#sliceFailure = this.fail(error);
  }

  protected clearCommandFailure(): void {
    this.#commandFailure = null;
    this.#showLatestFailure();
  }

  protected clearSliceFailure(): void {
    this.#sliceFailure = null;
    this.#showLatestFailure();
  }

  protected async runCommand(command: () => Promise<void>): Promise<boolean> {
    try {
      await command();
      this.clearCommandFailure();
      return true;
    } catch (error) {
      this.failCommand(error);
      return false;
    }
  }

  protected trackSlice<T>(
    read: (offset: number, limit: number) => Promise<T>,
  ): (offset: number, limit: number) => Promise<T> {
    return async (offset, limit) => {
      try {
        const slice = await read(offset, limit);
        this.clearSliceFailure();
        return slice;
      } catch (error) {
        this.failSlice(error);
        throw error;
      }
    };
  }

  #showLatestFailure(): void {
    const latest = [this.#commandFailure, this.#sliceFailure]
      .filter((failure) => failure !== null)
      .sort((left, right) => right.failedAt - left.failedAt)[0];
    this.error = latest?.error ?? null;
  }
}

/** A single boolean setting owned by Rust and toggled from this window. */
export class BooleanSettingStore extends FailableStore {
  /** `null` until Rust has answered. */
  value = $state.raw<boolean | null>(null);

  readonly #get: () => Promise<boolean>;
  readonly #set: (enabled: boolean) => Promise<boolean>;
  /** Counts changes, so an older answer never overwrites a newer switch. */
  #changes = 0;

  constructor(get: () => Promise<boolean>, set: (enabled: boolean) => Promise<boolean>) {
    super();
    this.#get = get;
    this.#set = set;
  }

  /** Asks once. Only this window changes the switch, so there is nothing to follow. */
  async connect(): Promise<() => void> {
    const changes = this.#changes;
    try {
      const enabled = await this.#get();
      if (changes === this.#changes) this.value = enabled;
    } catch (error) {
      this.fail(error);
    }
    return () => {};
  }

  async set(enabled: boolean): Promise<void> {
    this.#changes += 1;
    try {
      this.value = await this.#set(enabled);
      this.error = null;
    } catch (error) {
      this.fail(error);
    }
  }
}

/**
 * Waits for subscriptions started together, adding each stop function to `stops`. It
 * throws the first failure only once all have settled, so none is left listening.
 */
export async function subscribeAll(
  stops: (() => void)[],
  subscriptions: Promise<() => void>[],
): Promise<void> {
  const settled = await Promise.allSettled(subscriptions);
  for (const result of settled) if (result.status === 'fulfilled') stops.push(result.value);
  const failed = settled.find((result) => result.status === 'rejected');
  if (failed) throw failed.reason;
}

/**
 * Subscribes before fetching the initial snapshot so events arriving while the
 * initial read is in flight are never missed, and guarantees the returned stop
 * function cleans up the listener even if the initial fetch rejects.
 */
export async function connectAndSync<T>(
  subscribe: (onValue: (value: T) => void) => Promise<() => void>,
  fetch: () => Promise<T>,
  apply: (value: T, fromEvent: boolean) => void,
  onError: (error: unknown) => void,
): Promise<() => void> {
  let stop = () => {};
  try {
    stop = await subscribe((value) => apply(value, true));
    apply(await fetch(), false);
  } catch (error) {
    onError(error);
  }
  return () => stop();
}
