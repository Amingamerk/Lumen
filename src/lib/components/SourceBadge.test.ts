import { render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import SourceBadge from './SourceBadge.svelte';

describe('SourceBadge', () => {
  it('renders badge with source and title', () => {
    const { container } = render(SourceBadge, { source: 'youtube', badge: 'YT' });

    const badge = container.querySelector('.badge');
    expect(badge).toBeTruthy();
    expect(badge?.getAttribute('data-source')).toBe('youtube');
    expect(badge?.getAttribute('title')).toContain('YouTube');
  });

  it('renders badge with translate=no', () => {
    const { container } = render(SourceBadge, { source: 'spotify', badge: 'SP' });

    const badge = container.querySelector('.badge');
    expect(badge).toBeTruthy();
    expect(badge?.getAttribute('translate')).toBe('no');
  });

  it('renders badge text', () => {
    render(SourceBadge, { source: 'soundcloud', badge: 'SC' });

    expect(screen.getByText('SC')).toBeTruthy();
  });
});
