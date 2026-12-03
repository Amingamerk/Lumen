import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import DisconnectButton from './DisconnectButton.svelte';

const ask = async () => {
  const ondisconnect = vi.fn();
  render(DisconnectButton, { ondisconnect });
  await fireEvent.click(screen.getByRole('button', { name: 'Disconnect' }));
  return ondisconnect;
};

describe('DisconnectButton', () => {
  it('asks first and only disconnects on the second answer', async () => {
    const ondisconnect = await ask();
    expect(ondisconnect).not.toHaveBeenCalled();

    await fireEvent.click(screen.getByRole('button', { name: 'Yes, disconnect' }));

    expect(ondisconnect).toHaveBeenCalledTimes(1);
  });

  it('moves focus to Cancel when the question opens', async () => {
    await ask();

    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Cancel' }));
  });

  it('gives focus back to Disconnect after a keyboard Cancel', async () => {
    await ask();

    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }), { detail: 0 });

    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Disconnect' }));
  });

  it('closes the question on Escape and gives focus back', async () => {
    await ask();

    await fireEvent.keyDown(screen.getByRole('group'), { key: 'Escape' });

    expect(screen.queryByRole('group')).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Disconnect' }));
  });

  it('closes the question when focus leaves the control', async () => {
    await ask();

    await fireEvent.focusOut(screen.getByRole('group'), { relatedTarget: document.body });

    expect(screen.queryByRole('group')).toBeNull();
  });

  it('keeps the question while focus moves between its own buttons', async () => {
    await ask();
    const yes = screen.getByRole('button', { name: 'Yes, disconnect' });

    await fireEvent.focusOut(screen.getByRole('button', { name: 'Cancel' }), { relatedTarget: yes });

    expect(screen.getByRole('group')).not.toBeNull();
  });
});
