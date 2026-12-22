/**
 * A component in a chunk of its own, loaded the first time it is asked for and
 * kept from then on. It keeps what is rarely opened out of the first load.
 */
export function lazy<T>(load: () => Promise<{ default: T }>) {
  let component = $state.raw<T>();
  let loading: Promise<void> | undefined;
  /** Whether it was asked for while a preload was running. */
  let wanted = false;

  function start(preloading: boolean): Promise<void> {
    // A click counts only for the load it waited on.
    wanted = false;
    loading = load().then(
      (module) => {
        component = module.default;
      },
      (error: unknown) => {
        loading = undefined;
        console.error('Could not load a part of the app', error);
        // Nothing would ask again for what is already being waited for.
        if (preloading && wanted) void start(false);
      },
    );
    return loading;
  }

  return {
    /** Loads it before it is asked for. A failure is tried again when it is. */
    preload(): Promise<void> {
      return loading ?? start(true);
    },
    /** `undefined` while it loads; a failed load is tried again when next asked. */
    get current(): T | undefined {
      if (!component) {
        if (!loading) void start(false);
        wanted = true;
      }
      return component;
    },
  };
}
