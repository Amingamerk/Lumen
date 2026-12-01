import { fireEvent, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import ReplaceDialog from './ReplaceDialog.svelte';

afterEach(() => (document.body.innerHTML = ''));

describe('ReplaceDialog focus', () => {
  it('still closes on Escape after the focused Search button disables itself', async () => {
    const onclose = vi.fn();
    const { getByRole, getByLabelText } = render(ReplaceDialog, {
      title: 'Low Tide',
      query: 'low tide',
      onsearch: () => new Promise(() => {}),
      onuse: vi.fn(),
      onclose,
    } as never);
    const search = getByRole('button', { name: 'Search' });
    await fireEvent.click(search);
    // The disabled button loses the focus to the body, as in a browser.
    (document.activeElement as HTMLElement).blur();
    (search as HTMLButtonElement).disabled = true;
    getByLabelText('Search YouTube Music').focus();
    (document.activeElement as HTMLElement).blur();
    expect(document.activeElement).toBe(document.body);

    await fireEvent.keyDown(document.body, { key: 'Tab' });
    expect(document.activeElement).toBe(getByRole('button', { name: 'Close' }));

    (document.activeElement as HTMLElement).blur();
    await fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(onclose).toHaveBeenCalledOnce();
  });
});
