import { render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, it } from 'vitest';
import LampIcon from 'phosphor-svelte/lib/LampIcon';
import EmptyState from './EmptyState.svelte';

function body(text = 'Try a different search') {
  return createRawSnippet(() => ({ render: () => `<span>${text}</span>` }));
}

describe('EmptyState', () => {
  it('renders the title and children', () => {
    render(EmptyState, {
      Icon: LampIcon,
      title: 'No tracks found',
      children: body('Try a different search'),
    });

    const h2 = screen.getByRole('heading', { name: 'No tracks found' });
    expect(h2).toBeTruthy();
    expect(screen.getByText('Try a different search')).toBeTruthy();
  });

  it('renders the icon svg', () => {
    render(EmptyState, {
      Icon: LampIcon,
      title: 'No tracks found',
      children: body(),
    });

    const svg = screen.getByRole('img', { hidden: true });
    expect(svg).toBeTruthy();
  });

  it('has lamp div', () => {
    const { container } = render(EmptyState, {
      Icon: LampIcon,
      title: 'No tracks found',
      children: body(),
    });

    const lampDiv = container.querySelector('div.lamp');
    expect(lampDiv).toBeTruthy();
  });
});
