import { render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, it } from 'vitest';
import type { Route } from '../ipc';
import MainFrame from './MainFrame.svelte';

function body(text = 'Page body') {
  return createRawSnippet(() => ({ render: () => `<p>${text}</p>` }));
}

function open(view: Route['view'] | undefined, pageKey = view) {
  return render(MainFrame, { view, pageKey, children: body() });
}

function scroller(container: HTMLElement): HTMLElement {
  const found = container.querySelector<HTMLElement>('[data-scroller]');
  if (!found) throw new Error('the page has no scroller');
  return found;
}

describe('MainFrame', () => {
  it('shows the page inside a main landmark that can take the focus', () => {
    const { container } = open('home');
    const main = screen.getByRole('main');

    expect(main.contains(screen.getByText('Page body'))).toBe(true);
    expect(main.getAttribute('data-view')).toBe('home');
    expect(scroller(container)).toBeTruthy();

    main.focus();

    expect(document.activeElement).toBe(main);
    expect(main.tabIndex).toBe(-1);
  });

  it('marks no view before one is known and still shows the page', () => {
    open(undefined);
    const main = screen.getByRole('main');

    expect(main.getAttribute('data-view')).toBeNull();
    expect(screen.getByText('Page body')).toBeTruthy();
  });

  it('starts each page at the top', async () => {
    const { container, rerender } = open('home', 'home');
    const first = scroller(container);
    first.scrollTop = 240;

    await rerender({ view: 'library', pageKey: 'library', children: body() });

    // The scroller stays; only the page is new.
    expect(scroller(container)).toBe(first);
    expect(first.scrollTop).toBe(0);
    expect(screen.getByText('Page body')).toBeTruthy();
  });

  it('glows on Home, Discover and Library only, with one persistent beam', async () => {
    const { container, rerender } = open('home');
    const beam = container.querySelector('.beam');
    expect(beam).toBeTruthy();

    for (const view of ['discover', 'library'] as const) {
      await rerender({ view, pageKey: view, children: body() });
      expect(container.querySelector('.beam')).toBe(beam);
    }

    await rerender({ view: 'settings', pageKey: 'settings', children: body() });

    expect(container.querySelector('.beam')).toBeNull();
  });
});
