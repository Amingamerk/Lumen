import { render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import type { Snippet } from 'svelte';
import EmptyState from './EmptyState.svelte';

import LampIcon from 'phosphor-svelte/lib/LampIcon';



describe('EmptyState', () => {
  it('renders the title', () => {
    render(EmptyState, {
      Icon: LampIcon,
      title: 'No tracks found',
      children: (() => {}) as Snippet,
    });

    const h2 = screen.getByRole('heading', { name: 'No tracks found' });
    expect(h2).toBeTruthy();
  });

  it('renders the icon svg', () => {
    render(EmptyState, {
      Icon: LampIcon,
      title: 'No tracks found',
      children: (() => {}) as Snippet,
    });

    const svg = screen.getByRole('img', { hidden: true });
    expect(svg).toBeTruthy();
  });

  it('has lamp div', () => {
    const { container } = render(EmptyState, {
      Icon: LampIcon,
      title: 'No tracks found',
      children: (() => {}) as Snippet,
    });

    const lampDiv = container.querySelector('div.lamp');
    expect(lampDiv).toBeTruthy();
  });
});
