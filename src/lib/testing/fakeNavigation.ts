import type { AppSnapshot, NavigationState, PanelWidths, Route } from '../ipc';
import type { FakeContext } from './fakeContext';
import { snapshot } from './fixtures';

interface Place {
  route: Route;
  entry: number;
}

export function createFakeNavigation(
  ctx: FakeContext,
  { announce = true, hasPlaylist }: { announce?: boolean; hasPlaylist: (id: string) => boolean },
) {
  const handlers = new Set<(navigation: NavigationState) => void>();
  let revision = 0;
  let current: Route = { view: 'home' };
  let entry = 0;
  let entries = 0;
  // The route history, as Rust keeps it: the nearest place is last.
  const behind: Place[] = [];
  const ahead: Place[] = [];

  /** Announces `current` the way Rust does. */
  function show() {
    part.emit({
      route: current,
      queueOpen: false,
      canGoBack: behind.length > 0,
      canGoForward: ahead.length > 0,
      entry,
      revision: ++revision,
    });
  }

  function goTo(route: Route) {
    if (JSON.stringify(route) !== JSON.stringify(current)) {
      behind.push({ route: current, entry });
      ahead.length = 0;
      current = route;
      entry = ++entries;
    }
  }

  function step(from: Place[], to: Place[]) {
    const next = from.pop();
    if (!next) return;
    to.push({ route: current, entry });
    ({ route: current, entry } = next);
    show();
  }

  const part = {
    requested: [] as Route[],
    failNavigate: null as string | null,
    failSnapshot: null as Error | null,
    beforeSnapshot: null as (() => void) | null,
    /** What `getPanelWidths` answers, and what `setPanelWidths` keeps. */
    panelWidths: { left: 264, right: 320 } as PanelWidths,
    savedPanelWidths: [] as PanelWidths[],
    failPanelWidths: null as string | null,
    sidebarCollapsed: false,
    get listeners() {
      return handlers.size;
    },
    emit(navigation: NavigationState) {
      for (const handler of handlers) handler(navigation);
    },
    async getAppState(): Promise<AppSnapshot> {
      ctx.calls.push('getAppState');
      if (part.failSnapshot) throw part.failSnapshot;
      part.beforeSnapshot?.();
      return snapshot();
    },
    async navigate(route: Route) {
      part.requested.push(route);
      // Rust rejects with a plain string.
      if (part.failNavigate) throw part.failNavigate;
      if (route.view === 'playlist' && !hasPlaylist(route.id)) {
        throw `there is no playlist with the id “${route.id}”`;
      }
      goTo(route);
      if (announce) show();
    },
    async goBack() {
      await ctx.command('goBack');
      step(behind, ahead);
    },
    async goForward() {
      await ctx.command('goForward');
      step(ahead, behind);
    },
    async getPanelWidths(): Promise<PanelWidths> {
      ctx.calls.push('getPanelWidths');
      if (part.failPanelWidths) throw part.failPanelWidths;
      return part.panelWidths;
    },
    async setPanelWidths(widths: PanelWidths): Promise<PanelWidths> {
      part.savedPanelWidths.push(widths);
      if (part.failPanelWidths) throw part.failPanelWidths;
      part.panelWidths = widths;
      return widths;
    },
    async getSidebarCollapsed(): Promise<boolean> {
      ctx.calls.push('getSidebarCollapsed');
      return part.sidebarCollapsed;
    },
    async setSidebarCollapsed(collapsed: boolean): Promise<boolean> {
      ctx.calls.push('setSidebarCollapsed');
      part.sidebarCollapsed = collapsed;
      return collapsed;
    },
    async onNavigationChanged(handler: (navigation: NavigationState) => void) {
      ctx.calls.push('onNavigationChanged');
      handlers.add(handler);
      return () => {
        handlers.delete(handler);
      };
    },
  };

  function leaveDeletedPlaylist(id: string) {
    // Like Rust: a page whose playlist is gone gives way to the Library.
    if (current.view === 'playlist' && current.id === id) {
      current = { view: 'library' };
      entry = ++entries;
      show();
    }
  }

  return { part, leaveDeletedPlaylist };
}
