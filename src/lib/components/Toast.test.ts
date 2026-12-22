import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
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

describe('Toast with an action', () => {
  const action = () => ({ label: 'Undo', run: vi.fn() });

  it('has a button only when there is something to press', async () => {
    const run = action();
    const { rerender } = render(Toast, { message: 'Removed', info: true, ondismiss: vi.fn() });
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();

    await rerender({ action: run });
    await fireEvent.click(screen.getByRole('button', { name: 'Undo' }));

    expect(run.run).toHaveBeenCalledTimes(1);
    // The message alone is read out.
    expect(screen.getByRole('status').textContent?.trim()).toBe('Removed');
  });

  it('says it is held while it has the focus or the pointer', async () => {
    const onhold = vi.fn();
    render(Toast, { message: 'Removed', action: action(), onhold, ondismiss: vi.fn() });
    const button = screen.getByRole('button', { name: 'Undo' });
    const notice = document.querySelector('.toast') as Element;

    await fireEvent.pointerEnter(notice);
    expect(onhold).toHaveBeenLastCalledWith(true);
    button.focus();
    await fireEvent.pointerLeave(notice);
    expect(onhold).toHaveBeenLastCalledWith(true);
    button.blur();
    await waitFor(() => expect(onhold).toHaveBeenLastCalledWith(false));
  });

  it('gives the focus back when it goes', () => {
    const opener = document.body.appendChild(document.createElement('button'));
    opener.focus();
    const { unmount } = render(Toast, { message: 'Removed', action: action(), ondismiss: vi.fn() });
    screen.getByRole('button', { name: 'Undo' }).focus();

    unmount();

    expect(document.activeElement).toBe(opener);
    opener.remove();
  });
});
