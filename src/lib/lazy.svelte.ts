/**
 * A component in a chunk of its own, loaded the first time it is asked for and
 * kept from then on. It keeps what is rarely opened out of the first load.
 */
export function lazy<T>(load: () => Promise<{ default: T }>) {
  let component = $state.raw<T>();
  let loading = false;
  return {
    /** `undefined` while it loads; a failed load is tried again when next asked. */
    get current(): T | undefined {
      if (!component && !loading) {
        loading = true;
        void load().then(
          (module) => (component = module.default),
          (error: unknown) => {
            loading = false;
            console.error('Could not load a part of the app', error);
          },
        );
      }
      return component;
    },
  };
}
