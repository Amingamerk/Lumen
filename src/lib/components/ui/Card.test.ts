import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { snippet } from '../../testing/snippet';
import Card from './Card.svelte';

const base = {
  title: 'Night Market',
  cover: snippet('<div data-cover></div>'),
  subtitle: snippet('<span>Album</span>'),
};

describe('Card', () => {
  it('shows the cover, the title and the line under it', () => {
    const { container } = render(Card, base);

    expect(screen.getByText('Night Market')).toBeTruthy();
    expect(screen.getByText('Album')).toBeTruthy();
    expect(container.querySelector('[data-cover]')).toBeTruthy();
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
  });

  it('opens as a link, with a play button of its own', async () => {
    const onopen = vi.fn();
    const onplay = vi.fn();
    render(Card, { ...base, href: '#hit/1', label: 'Open Night Market', onopen, onplay });

    const followed = await fireEvent.click(screen.getByRole('link', { name: 'Open Night Market' }));
    // The link itself must not move the page: Rust owns the route.
    expect(followed).toBe(false);
    expect([onopen.mock.calls.length, onplay.mock.calls.length]).toEqual([1, 0]);

    await fireEvent.click(screen.getByRole('button', { name: 'Play Night Market' }));
    expect([onopen.mock.calls.length, onplay.mock.calls.length]).toEqual([1, 1]);
  });

  it('plays when pressed if it opens nothing, with the play circle as a sign only', async () => {
    const onplay = vi.fn();
    const { container } = render(Card, { ...base, label: 'Play it', onplay });

    expect(screen.getAllByRole('button')).toHaveLength(1);
    expect(container.querySelector('.card-play')?.getAttribute('aria-hidden')).toBe('true');
    await fireEvent.click(screen.getByRole('button', { name: 'Play it' }));

    expect(onplay).toHaveBeenCalledOnce();
  });

  it('has nothing to press while it is switched off', () => {
    const { container } = render(Card, {
      ...base,
      off: true,
      href: '#hit/1',
      onopen: () => {},
      onplay: () => {},
    });

    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
    expect(container.querySelector('.card-off')?.getAttribute('title')).toBe('Night Market');
  });

  it('marks a round cover, as artists have', () => {
    const { container } = render(Card, { ...base, round: true });

    expect(container.querySelector('.card')?.hasAttribute('data-round')).toBe(true);
  });

  it('opens context menu on right-click', async () => {
    const onplay = vi.fn();
    const onopen = vi.fn();
    const { container } = render(Card, { ...base, onplay, onopen, href: '#hit/1' });
    const cardEl = container.querySelector('.card') as HTMLElement;

    await fireEvent.contextMenu(cardEl);
    expect(screen.getByRole('menu', { name: 'Night Market' })).toBeTruthy();
    expect(screen.getByRole('menuitem', { name: 'Play' })).toBeTruthy();
    expect(screen.getByRole('menuitem', { name: 'Open' })).toBeTruthy();
  });

  it('opens context menu on Shift+F10 or ContextMenu key', async () => {
    const onplay = vi.fn();
    const { container } = render(Card, { ...base, onplay });
    const cardEl = container.querySelector('.card') as HTMLElement;

    await fireEvent.keyDown(cardEl, { key: 'F10', shiftKey: true });
    expect(screen.getByRole('menu', { name: 'Night Market' })).toBeTruthy();

    await fireEvent.keyDown(document.activeElement as Element, { key: 'Escape' });
    expect(screen.queryByRole('menu')).toBeNull();

    await fireEvent.keyDown(cardEl, { key: 'ContextMenu' });
    expect(screen.getByRole('menu', { name: 'Night Market' })).toBeTruthy();
  });
});
