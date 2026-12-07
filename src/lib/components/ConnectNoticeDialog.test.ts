import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import ConnectNoticeDialog from './ConnectNoticeDialog.svelte';

type Service = 'youtube' | 'soundcloud' | 'spotify-import' | 'spotify-playback';

function open(service: Service) {
  const onconfirm = vi.fn();
  const oncancel = vi.fn();
  const view = render(ConnectNoticeDialog, { service, onconfirm, oncancel });
  return { onconfirm, oncancel, view };
}

const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;

describe('ConnectNoticeDialog', () => {
  it.each([
    ['youtube', 'YouTube Music', 'YouTube Music'],
    ['soundcloud', 'SoundCloud', 'SoundCloud'],
    ['spotify-import', 'Spotify import', 'Spotify'],
  ] as const)('explains the %s sign-in and goes on when asked', async (service, title, site) => {
    const { onconfirm, oncancel } = open(service);

    expect(screen.getByRole('dialog', { name: `Before you connect ${title}` })).toBeTruthy();
    expect(screen.getByText(/not an official API/)).toBeTruthy();
    expect(screen.getByText(/Windows Credential Manager/)).toBeTruthy();
    expect(screen.queryByRole('checkbox')).toBeNull();
    expect(document.activeElement).toBe(button('Cancel'));

    await fireEvent.click(button(`Continue to ${site}`));
    expect(onconfirm).toHaveBeenCalledOnce();
    expect(oncancel).not.toHaveBeenCalled();
  });

  it.each(['Cancel', 'Close'])('only cancels on %s', async (name) => {
    const { onconfirm, oncancel } = open('youtube');

    await fireEvent.click(button(name));

    expect(oncancel).toHaveBeenCalledOnce();
    expect(onconfirm).not.toHaveBeenCalled();
  });

  it('only cancels on Escape and on a click outside', async () => {
    const { onconfirm, oncancel } = open('soundcloud');

    await fireEvent.click(screen.getByRole('dialog'));
    expect(oncancel).not.toHaveBeenCalled();

    await fireEvent.keyDown(document.body, { key: 'Escape' });
    await fireEvent.click(screen.getByRole('presentation'));

    expect(oncancel).toHaveBeenCalledTimes(2);
    expect(onconfirm).not.toHaveBeenCalled();
  });

  it('needs the separate account ticked, every time, for playback', async () => {
    const first = open('spotify-playback');

    expect(screen.getByText(/may get banned/)).toBeTruthy();
    expect(button('Continue to Spotify').disabled).toBe(true);

    const box = screen.getByRole('checkbox', {
      name: 'I am using a separate free Spotify account, not my main one',
    });
    await fireEvent.click(box);
    expect(button('Continue to Spotify').disabled).toBe(false);
    await fireEvent.click(button('Continue to Spotify'));
    expect(first.onconfirm).toHaveBeenCalledOnce();

    first.view.unmount();
    open('spotify-playback');
    expect((screen.getByRole('checkbox') as HTMLInputElement).checked).toBe(false);
    expect(button('Continue to Spotify').disabled).toBe(true);
  });
});
