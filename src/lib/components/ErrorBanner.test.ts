import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import ErrorBanner from './ErrorBanner.svelte';

describe('ErrorBanner', () => {
  it('renders error message when sources have errors', () => {
    render(ErrorBanner, {
      sources: [{ error: 'Failed to load', failedAt: Date.now() }],
      loaded: true,
      ondismiss: vi.fn(),
    });

    expect(screen.getByRole('alert')).toBeTruthy();
    expect(screen.getByText('That did not work. Try again. Details: Failed to load')).toBeTruthy();
  });

  it('renders restart message when not loaded', () => {
    render(ErrorBanner, {
      sources: [{ error: 'Some error', failedAt: Date.now() }],
      loaded: false,
      ondismiss: vi.fn(),
    });

    expect(screen.getByRole('alert')).toBeTruthy();
    expect(screen.getByText('Lumen could not load. Restart Lumen to try again. Details: Some error')).toBeTruthy();
  });

  it('does not render when there is no message', () => {
    render(ErrorBanner, {
      sources: [],
      loaded: true,
      ondismiss: vi.fn(),
    });

    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('calls ondismiss on button click', async () => {
    const onDismiss = vi.fn();
    render(ErrorBanner, {
      sources: [{ error: 'Failed', failedAt: Date.now() }],
      loaded: true,
      ondismiss: onDismiss,
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss the error' }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it('has accessible aria-label on dismiss button', () => {
    render(ErrorBanner, {
      sources: [{ error: 'Failed', failedAt: Date.now() }],
      loaded: true,
      ondismiss: vi.fn(),
    });

    const button = screen.getByRole('button', { name: 'Dismiss the error' });
    expect(button).toBeTruthy();
  });

  it('has role=alert on the message div', () => {
    render(ErrorBanner, {
      sources: [{ error: 'Failed', failedAt: Date.now() }],
      loaded: true,
      ondismiss: vi.fn(),
    });

    const alertDiv = screen.getByRole('alert');
    expect(alertDiv).toBeTruthy();
  });

  it.each(['YouTube Music', 'SoundCloud', 'Spotify playback'] as const)(
    'names %s and offers its login',
    async (service) => {
      const onlogin = vi.fn();
      render(ErrorBanner, {
        sources: [],
        expired: [{ service, onlogin }],
        loaded: true,
        ondismiss: vi.fn(),
      });

      expect(screen.getByText(`${service} needs a new login.`)).toBeTruthy();
      await fireEvent.click(screen.getByRole('button', { name: `Log in again to ${service}` }));
      expect(onlogin).toHaveBeenCalledTimes(1);
    },
  );
});
