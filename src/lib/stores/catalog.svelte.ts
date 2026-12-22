import { setFailure } from '../errors';
import { subscribeAll } from './base.svelte';
import type {
  Bridge,
  DiscoverView,
  HitPage,
  HomeRecs,
  HomeView,
  SearchKind,
  SearchView,
  SourceFilter,
} from '../ipc';

/**
 * A mirror of the Home shelves (kept fresh by the library events) and the search Rust builds. Each view asks when it
 * opens, and the search also follows its events. No searching or filtering happens here.
 */
export class CatalogStore {
  home = $state.raw<HomeView | null>(null);
  /** The source chip chosen on Home. Rust filters the shelves by it. */
  homeSource = $state.raw<SourceFilter>('all');
  /** Home's recommendation rows. The last visit's stay until this visit's arrive. */
  recs = $state.raw<HomeRecs | null>(null);
  /** The Discover page. The last answer stays until a newer one arrives. */
  discover = $state.raw<DiscoverView | null>(null);
  /** The source chip chosen on Discover. Rust filters the sections by it. */
  discoverSource = $state.raw<SourceFilter>('all');
  search = $state.raw<SearchView | null>(null);
  /** What is typed in the search field during this visit. Rust remembers what was submitted. */
  typed = $state.raw<string | null>(null);
  /** The source chip chosen during this visit. */
  chosenFilter = $state.raw<SourceFilter | null>(null);
  /** The page the last opened search hit has, as Rust answered. */
  hitPage = $state.raw<HitPage | null>(null);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  #homeAsks = 0;
  #recAsks = 0;
  #discoverAsks = 0;
  #pageAsks = 0;
  #homeWatchers = 0;
  #homeDirty = false;
  #homePending = false;
  /** Whether every change to Home and the search is heard. */
  #listening = false;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring the search and what changes Home. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const stops: (() => void)[] = [];
    try {
      // Refresh Home immediately while it is visible; otherwise mark it dirty for the next visit.
      const refresh = () => {
        if (this.#homeWatchers > 0) void this.loadHome();
        else if (this.home || this.#homePending) this.#homeDirty = true;
      };
      await subscribeAll(stops, [
        this.#bridge.onSearchChanged((view) => this.#applySearch(view)),
        this.#bridge.onLikesChanged(refresh),
        this.#bridge.onHistoryChanged(refresh),
        this.#bridge.onPlaylistsChanged(refresh),
      ]);
      this.#listening = true;
    } catch (error) {
      setFailure(this, error);
    }
    return () => stops.forEach((stop) => stop());
  }

  /** Marks Home as visible, loading it now if needed or dirty, and returns a cleanup. */
  watchHome(): () => void {
    this.#homeWatchers += 1;
    if (this.#homeDirty || (this.home === null && !this.#homePending)) {
      this.#homeDirty = false;
      void this.loadHome();
    }
    return () => {
      this.#homeWatchers = Math.max(0, this.#homeWatchers - 1);
    };
  }

  /**
   * Asks for Home before its page is there, unless it has been asked for already. Without
   * its changes being heard it is left to the page, so the failure stays on show.
   */
  prefetchHome(): void {
    if (this.#listening && this.home === null && !this.#homePending) void this.loadHome();
  }

  loadHome(): Promise<void> {
    this.#homeDirty = false;
    this.#homePending = true;
    const ask = ++this.#homeAsks;
    return this.#ask(
      () => this.#bridge.getHome(this.homeSource === 'all' ? null : this.homeSource),
      // An answer to an older question does not replace a newer one.
      (home) => {
        if (ask === this.#homeAsks) this.home = home;
      },
    ).finally(() => {
      if (ask === this.#homeAsks) this.#homePending = false;
    });
  }

  /** Home's source chip: Rust is asked for the shelves of that source. */
  setHomeSource(source: SourceFilter): Promise<void> {
    this.homeSource = source;
    return this.loadHome();
  }

  /**
   * Asks for the recommendation rows, once for each visit of Home. No event asks again, so the
   * cards stay where they are while Home is open.
   */
  async loadRecs(): Promise<void> {
    const ask = ++this.#recAsks;
    let found: HomeRecs | null = null;
    await this.#ask(
      () => this.#bridge.getHomeRecs(),
      (answer) => (found = answer),
    );
    // A failed ask keeps the rows there were. With none, the rows are empty, not unknown.
    if (ask === this.#recAsks) this.recs = found ?? this.recs ?? { because: null, more: [], rediscover: [] };
  }

  /**
   * Asks for the Discover page, once for each visit and for each chip. No event asks again, so
   * the cards stay where they are while the page is open.
   */
  openDiscover(): Promise<void> {
    return this.#loadDiscover();
  }

  /** Discover's source chip. */
  setDiscoverSource(source: SourceFilter): Promise<void> {
    this.discoverSource = source;
    return this.#loadDiscover();
  }

  async #loadDiscover(): Promise<void> {
    const ask = ++this.#discoverAsks;
    const source = this.discoverSource === 'all' ? null : this.discoverSource;
    let answered = false;
    await this.#ask(
      () => this.#bridge.getDiscover(source),
      (view) => {
        answered = true;
        if (ask === this.#discoverAsks) this.discover = view;
      },
    );
    // The page on show stays, so the chip goes back to the source it belongs to.
    if (!answered && ask === this.#discoverAsks && this.discover) {
      this.discoverSource = this.discover.source ?? 'all';
    }
  }

  /**
   * Asks Rust for the page of the hit `id`. Rust sends one request to the service at most, and
   * none for a page it holds, nor for a page that failed before unless `retry` says the user
   * asked again. Another page's answer, arriving late, is dropped.
   */
  async loadHitPage(id: string, retry = false): Promise<void> {
    const ask = ++this.#pageAsks;
    if (this.hitPage?.hit.id !== id) this.hitPage = null;
    await this.#ask(
      () => this.#bridge.getHitPage(id, retry),
      (page) => {
        if (ask === this.#pageAsks) this.hitPage = page;
      },
    );
  }

  /** Fetches the search Rust remembers. */
  openSearch(): Promise<void> {
    return this.#ask(
      () => this.#bridge.getSearch(),
      (view) => this.#applySearch(view),
    );
  }

  /** The source chip on show. */
  get filter(): SourceFilter {
    return this.chosenFilter ?? this.search?.filter ?? 'all';
  }

  /** Submits what the search field holds, under the chip on show. */
  async submitDraft(): Promise<void> {
    // Without the search Rust remembers, its chip would be overridden with All.
    if (!this.search) await this.openSearch();
    await this.submitSearch(this.typed ?? this.search?.query ?? '', this.filter);
  }

  /** A visit to Search is over: the field and the chips follow Rust again. */
  forgetDraft(): void {
    this.typed = null;
    this.chosenFilter = null;
  }

  submitSearch(query: string, filter: SourceFilter): Promise<void> {
    return this.#ask(
      () => this.#bridge.submitSearch(query, filter),
      () => {},
    );
  }

  setSearchFilter(filter: SourceFilter): Promise<void> {
    return this.#ask(
      () => this.#bridge.setSearchFilter(filter),
      () => {},
    );
  }

  /** The type chip. Rust shows what is known or searches; nothing is asked from here. */
  setSearchKind(kind: SearchKind): Promise<void> {
    return this.#ask(
      () => this.#bridge.setSearchKind(kind),
      () => {},
    );
  }

  /** Events and answers can overtake each other; the revision tells them apart. */
  #applySearch(view: SearchView) {
    if (view.revision >= (this.search?.revision ?? 0)) this.search = view;
  }

  async #ask<T>(request: () => Promise<T>, keep: (answer: T) => void): Promise<void> {
    try {
      keep(await request());
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
