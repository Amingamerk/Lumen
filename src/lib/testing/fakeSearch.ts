import type { HitPage, SearchKind, SearchView, SourceFilter } from '../ipc';
import type { FakeContext } from './fakeContext';
import { searchView } from './search';

type Answer = (
  query: string,
  filter: SourceFilter,
  kind: SearchKind,
) => SearchView | Promise<SearchView>;

export function createFakeSearch(ctx: FakeContext) {
  let searchRevision = 0;
  const searchHandlers = new Set<(view: SearchView) => void>();

  /** Answers a search the way Rust does: with an event. */
  async function announceSearch() {
    const revision = ++searchRevision;
    const { query, filter, kind } = part.remembered;
    const view = await part.answer(query, filter, kind);
    part.emitSearch({ ...view, revision });
  }

  const part = {
    /** What was submitted with Enter or "Try again". */
    searches: [] as { query: string; filter: SourceFilter }[],
    filterChanges: [] as SourceFilter[],
    kindChanges: [] as SearchKind[],
    remembered: { query: '', filter: 'all' as SourceFilter, kind: 'all' as SearchKind },
    answer: ((query, filter, kind) => searchView(query, filter, { kind })) as Answer,
    beforeRemembered: null as (() => Promise<void>) | null,
    /** The pages Rust would list, by hit id. A hit not here has no page. */
    pages: {} as Record<string, HitPage>,
    hitPageAsks: [] as string[],
    /** For each ask, whether the user asked for a retry. */
    hitPageRetries: [] as boolean[],
    failHitPage: null as string | null,
    beforeHitPage: null as (() => Promise<void>) | null,
    get searchListeners() {
      return searchHandlers.size;
    },
    emitSearch(view: SearchView) {
      for (const handler of searchHandlers) handler(view);
    },
    async getHitPage(id: string, retry: boolean): Promise<HitPage> {
      ctx.catalogCall('getHitPage');
      part.hitPageAsks.push(id);
      part.hitPageRetries.push(retry);
      await part.beforeHitPage?.();
      if (part.failHitPage) throw new Error(part.failHitPage);
      const page = part.pages[id];
      if (!page) throw new Error(`the result ${id} has no page to open`);
      return page;
    },
    async getSearch(): Promise<SearchView> {
      ctx.catalogCall('getSearch');
      const { query, filter, kind } = part.remembered;
      const asOf = searchRevision;
      await part.beforeRemembered?.();
      return { ...(await part.answer(query, filter, kind)), revision: asOf };
    },
    async submitSearch(query: string, filter: SourceFilter) {
      ctx.catalogCall('submitSearch');
      part.searches.push({ query, filter });
      part.remembered = { ...part.remembered, query, filter };
      await announceSearch();
    },
    async setSearchFilter(filter: SourceFilter) {
      ctx.catalogCall('setSearchFilter');
      part.filterChanges.push(filter);
      part.remembered = { ...part.remembered, filter };
      await announceSearch();
    },
    async setSearchKind(kind: SearchKind) {
      ctx.catalogCall('setSearchKind');
      part.kindChanges.push(kind);
      part.remembered = { ...part.remembered, kind };
      await announceSearch();
    },
    async onSearchChanged(handler: (view: SearchView) => void) {
      ctx.calls.push('onSearchChanged');
      searchHandlers.add(handler);
      return () => {
        searchHandlers.delete(handler);
      };
    },
  };

  return part;
}
