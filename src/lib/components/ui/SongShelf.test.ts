import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import SongShelf from './SongShelf.svelte';

const songs = [
  { id: 'a', title: 'Amber', meta: 'Mira Sol', hasArt: true },
  { id: 'b', title: 'Quiet Tide', meta: 'Mira Sol', hasArt: false },
];

describe('SongShelf', () => {
  it('lays the songs out as rows under its heading', () => {
    render(SongShelf, { props: { title: 'Songs for you', songs, onplay: () => {} } });

    expect(screen.getByRole('heading', { name: 'Songs for you' })).toBeTruthy();
    expect(screen.getByRole('list').getAttribute('data-layout')).toBe('songs');
    expect(screen.getAllByRole('listitem')).toHaveLength(2);
  });

  it('plays the song that is clicked, with its place in the shelf', async () => {
    const onplay = vi.fn();
    render(SongShelf, { props: { title: 'Songs', songs, onplay } });

    await fireEvent.click(screen.getByRole('button', { name: 'Play Quiet Tide, Mira Sol' }));

    expect(onplay).toHaveBeenCalledWith(songs[1], 1);
  });

  it('marks the song that is playing', () => {
    render(SongShelf, { props: { title: 'Songs', songs, onplay: () => {}, playing: 'a' } });

    const row = screen.getByRole('button', { name: 'Play Amber, Mira Sol' });
    expect(row.getAttribute('aria-current')).toBe('true');
    expect(row.querySelector('.track-title')?.hasAttribute('data-playing')).toBe(true);
  });

  it('switches off a song that cannot be played', async () => {
    const onplay = vi.fn();
    const off = [{ id: 'a', title: 'Amber', meta: 'Preview only · Mira Sol', hasArt: false, off: true }];
    render(SongShelf, { props: { title: 'Songs', songs: off, onplay } });

    const row = screen.getByRole<HTMLButtonElement>('button', { name: /amber/i });
    await fireEvent.click(row);

    expect(row.disabled).toBe(true);
    expect(onplay).not.toHaveBeenCalled();
  });

  it('asks for pictures through lumen://art only where a song has one', () => {
    const { container } = render(SongShelf, { props: { title: 'Songs', songs, onplay: () => {} } });

    const pictures = [...container.querySelectorAll('img')].map((img) => img.getAttribute('src'));
    expect(pictures).toHaveLength(1);
    expect(pictures[0]).toMatch(/lumen.*art/);
  });
});
