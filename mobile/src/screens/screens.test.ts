import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from '../App.svelte';
import { createDemoApi } from '../lib/demo';
import type { Api } from '../lib/types';

function demo(overrides: Partial<Api> = {}): Api {
  return { ...createDemoApi(0), ...overrides };
}

describe('mobile app', () => {
  it('has no audio element', async () => {
    const { container } = render(App, { api: demo() });
    await screen.findByText('Because you played Midnight City');
    expect(container.querySelector('audio')).toBeNull();
  });

  it('starts radio into the default playlist and confirms', async () => {
    const startRadio = vi.fn(async (_id: string, playlist: string) => ({ playlist, added: 25 }));
    render(App, { api: demo({ startRadio }) });
    await fireEvent.click(await screen.findByRole('button', { name: 'Start radio from Wait' }));
    await waitFor(() => expect(startRadio).toHaveBeenCalledWith('d1', 'Lumen Radio'));
    expect(await screen.findByText(/saved to "Lumen Radio" \(25 tracks\)/)).toBeTruthy();
  });

  it('shows gate status and masks secret fields', async () => {
    render(App, { api: demo() });
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    expect(await screen.findByText('Cooling down')).toBeTruthy();
    expect(screen.getByText('Expired')).toBeTruthy();
    for (const input of document.querySelectorAll('form input')) {
      expect(input.getAttribute('type')).toBe('password');
    }
  });

  it('saves a session and clears the field', async () => {
    const saveSession = vi.fn(async () => {});
    render(App, { api: demo({ saveSession }) });
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    const field = (await screen.findAllByLabelText('sp_dc cookie'))[0] as HTMLInputElement;
    await fireEvent.input(field, { target: { value: 'abc' } });
    await fireEvent.click(screen.getAllByRole('button', { name: 'Save session' })[2]);
    await waitFor(() => expect(saveSession).toHaveBeenCalledWith('spotify', 'abc'));
    await waitFor(() => expect(field.value).toBe(''));
  });

  it('finds and saves a manual match', async () => {
    const saveMatch = vi.fn(async () => {});
    render(App, { api: demo({ saveMatch }) });
    await fireEvent.click(screen.getByRole('button', { name: 'Matches' }));
    await fireEvent.click((await screen.findAllByRole('button', { name: 'Find a match' }))[1]);
    await fireEvent.click(screen.getByRole('button', { name: 'Search' }));
    await fireEvent.click(await screen.findByRole('button', { name: /^Use Kavinsky Nightcall by Original artist|^Use .* by Original artist/ }));
    await waitFor(() => expect(saveMatch).toHaveBeenCalledTimes(1));
    expect(await screen.findByText(/Matched "Nightcall"/)).toBeTruthy();
  });

  it('shows queue progress, runs an update and a backup', async () => {
    const runUpdate = vi.fn(async () => {});
    const backup = vi.fn(async () => ({ at: 'now' }));
    render(App, { api: demo({ runUpdate, backup }) });
    await fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    const bar = await screen.findByRole('progressbar');
    expect(bar.getAttribute('aria-valuenow')).toBe('32');
    await fireEvent.click(screen.getByRole('button', { name: 'Update SoundCloud' }));
    await waitFor(() => expect(runUpdate).toHaveBeenCalledWith('soundcloud'));
    await fireEvent.click(screen.getByRole('button', { name: 'Back up now' }));
    await waitFor(() => expect(backup).toHaveBeenCalled());
  });

  it('reports a failed request without leaking details', async () => {
    const home = vi.fn(async () => {
      throw Object.assign(new Error('boom cookie=secret'), { status: 500 });
    });
    render(App, { api: demo({ home }) });
    const toast = await screen.findByText(/Loading Home failed \(500\)/);
    expect(toast.textContent).not.toContain('secret');
  });
});
