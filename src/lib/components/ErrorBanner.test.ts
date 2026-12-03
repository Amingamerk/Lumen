import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import ErrorBanner from './ErrorBanner.svelte';

describe('ErrorBanner', () => {
  const onDismiss = vi.fn();

  it('renders error message when sources have errors', () => {
    render(ErrorBanner, {
      sources: [{ error: 'Failed to load', failedAt: Date.now() }],
      loaded: true,
      ondismiss: onDismiss,
    });

    expect(screen.getByRole('alert')).toBeTruthy();
    expect(screen.getByText('That did not work. Try again. Details: Failed to load')).toBeTruthy();
  });

  it('renders restart message when not loaded', () => {
    render(ErrorBanner, {
      sources: [{ error: 'Some error', failedAt: Date.now() }],
      loaded: false,
      ondismiss: onDismiss,
    });

    expect(screen.getByRole('alert')).toBeTruthy();
    expect(screen.getByText('Lumen could not load. Restart Lumen to try again. Details: Some error')).toBeTruthy();
  });

  it('does not render when there is no message', () => {
    render(ErrorBanner, {
      sources: [],
      loaded: true,
      ondismiss: onDismiss,
    });

    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('calls ondismiss on button click', async () => {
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
      ondismiss: onDismiss,
    });

    const button = screen.getByRole('button', { name: 'Dismiss the error' });
    expect(button).toBeTruthy();
  });

  it('has role=alert on the message div', () => {
    render(ErrorBanner, {
      sources: [{ error: 'Failed', failedAt: Date.now() }],
      loaded: true,
      ondismiss: onDismiss,
    });

    const alertDiv = screen.getByRole('alert');
    expect(alertDiv).toBeTruthy();
  });
});
