import { fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import Shelf from './Shelf.svelte';

function cards(...labels: string[]) {
  return createRawSnippet(() => ({
    render: () => `<li><p>${labels[0]}</p></li>`,
    setup: (node) => {
      const parent = node.parentNode;
      for (const label of labels.slice(1)) {
        const li = document.createElement('li');
        const p = document.createElement('p');
        p.textContent = label;
        li.append(p);
        parent?.insertBefore(li, node.nextSibling);
      }
    },
  }));
}

describe('Shelf', () => {
  it('shows the shelf title and its items', () => {
    render(Shelf, { props: { title: 'Recently played', children: cards('One', 'Two') } });

    expect(screen.getByRole('heading', { name: 'Recently played' })).toBeTruthy();
    expect(screen.getAllByRole('listitem')).toHaveLength(2);
    expect(screen.getByText('One')).toBeTruthy();
    expect(screen.getByText('Two')).toBeTruthy();
  });

  it('offers a show-all action when one is provided', async () => {
    const onall = vi.fn();
    render(Shelf, { props: { title: 'Playlists', children: cards('A'), onall } });

    await fireEvent.click(screen.getByRole('button', { name: /Show all/ }));

    expect(onall).toHaveBeenCalledOnce();
  });

  it('has no show-all action when none is provided', () => {
    render(Shelf, { props: { title: 'Playlists', children: cards('A') } });

    expect(screen.queryByRole('button', { name: /Show all/ })).toBeNull();
  });

  it('can carry a line above the title, a picture and its own button label', () => {
    const avatar = createRawSnippet(() => ({ render: () => '<span>avatar</span>' }));
    render(Shelf, {
      props: {
        title: 'Listen again',
        eyebrow: 'Your library',
        avatar,
        allLabel: 'More',
        onall: () => {},
        children: cards('A'),
      },
    });

    expect(screen.getByText('Your library')).toBeTruthy();
    expect(screen.getByText('avatar')).toBeTruthy();
    expect(screen.getByRole('button', { name: /^More ?Listen again$/ })).toBeTruthy();
  });

  it('can play everything it holds, beside the other button', async () => {
    const onplayall = vi.fn();
    render(Shelf, {
      props: { title: 'Liked songs', onplayall, onall: () => {}, children: cards('A') },
    });

    await fireEvent.click(screen.getByRole('button', { name: /^Play all ?Liked songs$/ }));

    expect(onplayall).toHaveBeenCalledOnce();
    expect(screen.getByRole('button', { name: /^Show all ?Liked songs$/ })).toBeTruthy();
  });

  it('does not show scroll controls when the row does not overflow', () => {
    render(Shelf, { props: { title: 'Playlists', children: cards('A', 'B') } });

    expect(screen.queryByRole('button', { name: 'Scroll Playlists back' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Scroll Playlists forward' })).toBeNull();
  });
});
