import type { Bridge, NavigationState, Route } from '../ipc';
import { FailableStore, connectAndSync } from './base.svelte';

/** A read-only mirror of the state Rust owns. It changes only on what Rust sends. */
export class AppStore extends FailableStore {
  navigation = $state.raw<NavigationState | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  connect(): Promise<() => void> {
    return connectAndSync(
      (apply) => this.#bridge.onNavigationChanged((navigation) => apply({ navigation })),
      () => this.#bridge.getAppState(),
      (snapshot) => this.#apply(snapshot.navigation),
      (error) => this.fail(error),
    );
  }

  navigate(route: Route): Promise<void> {
    return this.run(() => this.#bridge.navigate(route));
  }

  back(): Promise<void> {
    return this.navigation?.canGoBack ? this.run(() => this.#bridge.goBack()) : Promise.resolve();
  }

  forward(): Promise<void> {
    return this.navigation?.canGoForward
      ? this.run(() => this.#bridge.goForward())
      : Promise.resolve();
  }

  toggleQueue(): Promise<void> {
    return this.run(() => this.#bridge.toggleQueue());
  }

  #apply(next: NavigationState) {
    if (this.navigation && next.revision < this.navigation.revision) return;
    this.navigation = next;
  }
}
