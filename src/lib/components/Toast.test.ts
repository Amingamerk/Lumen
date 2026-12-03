import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import Toast from './Toast.svelte';

describe('Toast', () => {
  const onDismiss = vi.fn();

  it('renders message with alert role by default', () => {
    render(Toast, { message: 'Something went wrong', ondismiss: onDismiss });

    expect(screen.getByRole('alert')).toBeTruthy();
    expect(screen.getByText('Something went wrong')).toBeTruthy();
  });

  it('renders message with status role when info is true', () => {
    render(Toast, { message: 'All good', info: true, ondismiss: onDismiss });

    expect(screen.getByRole('status')).toBeTruthy();
    expect(screen.getByText('All good')).toBeTruthy();
  });

  it('renders dismiss button', () => {
    render(Toast, { message: 'Dismiss me', ondismiss: onDismiss });

    const button = screen.getByRole('button', { name: 'Dismiss' });
    expect(button).toBeTruthy();
  });

  it('calls ondismiss on button click', async () => {
    render(Toast, { message: 'Dismiss me', ondismiss: onDismiss });

    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it('has message text in toast', () => {
    render(Toast, { message: 'Test message', ondismiss: onDismiss });

    expect(screen.getByText('Test message')).toBeTruthy();
  });
});
