import { fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, it } from 'vitest';
import type { Route } from '../ipc';
import { snippet } from '../testing/snippet';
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

    // The scroller stays, with the top bar in it; only the page is new.
    expect(scroller(container)).toBe(first);
    expect(first.scrollTop).toBe(0);
    expect(screen.getByText('Page body')).toBeTruthy();
  });

  const withBar = () =>
    render(MainFrame, {
      view: 'home',
      pageKey: 'home',
      topbar: snippet('<p>Bar</p>'),
      children: body(),
    });

  it('holds the top bar inside the scroller and keeps it across pages', async () => {
    const { container, rerender } = withBar();
    const bar = screen.getByText('Bar');
    expect(scroller(container).contains(bar)).toBe(true);

    await rerender({ view: 'library', pageKey: 'library', children: body() });

    expect(screen.getByText('Bar')).toBe(bar);
  });

  it('fades the bar in as the page scrolls', async () => {
    const { container } = withBar();
    const fade = () =>
      (container.querySelector('.topbar') as HTMLElement).style.getPropertyValue('--fade');
    expect(fade()).toBe('0');

    scroller(container).scrollTop = 60;
    await fireEvent.scroll(scroller(container));
    expect(fade()).toBe('0.5');

    scroller(container).scrollTop = 900;
    await fireEvent.scroll(scroller(container));
    expect(fade()).toBe('1');
  });

  it('glows only on Home', async () => {
    const { container, rerender } = open('home');
    expect(container.querySelector('.beam')).toBeTruthy();

    await rerender({ view: 'library', pageKey: 'library', children: body() });

    expect(container.querySelector('.beam')).toBeNull();
  });
});
