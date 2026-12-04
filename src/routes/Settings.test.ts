import { render, screen, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import Settings from './Settings.svelte';

describe('Settings', () => {
  it('shows its title and an empty section for accounts, playback and about', () => {
    render(Settings);

    expect(screen.getByRole('heading', { level: 1 }).textContent?.trim()).toBe('Settings');
    for (const name of ['Accounts', 'Playback', 'About']) {
      const region = screen.getByRole('region', { name });
      expect(within(region).getByRole('heading', { level: 2 }).textContent?.trim()).toBe(name);
    }
  });
});
