// The building blocks of a track row.
import { render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import { snippet } from '../../testing/snippet';
import PlayingBars from './PlayingBars.svelte';
import RowActions from './RowActions.svelte';
import TrackIndex from './TrackIndex.svelte';
import TrackTitle from './TrackTitle.svelte';

describe('TrackTitle', () => {
  it('shows the title over its second line', () => {
    const { container } = render(TrackTitle, {
      title: 'Harbor Lights',
      metaTitle: 'Mira Sol',
      children: snippet('<span>Mira Sol</span>'),
    });

    const title = container.querySelector('.track-title');
    expect(title?.textContent).toBe('Harbor Lights');
    expect(title?.getAttribute('title')).toBe('Harbor Lights');
    expect(title?.hasAttribute('data-playing')).toBe(false);
    expect(container.querySelector('.track-meta')?.getAttribute('title')).toBe('Mira Sol');
  });

  it('marks the song that plays', () => {
    const { container } = render(TrackTitle, {
      title: 'Harbor Lights',
      playing: true,
      children: snippet('<span></span>'),
    });

    expect(container.querySelector('.track-title')?.hasAttribute('data-playing')).toBe(true);
  });
});

describe('PlayingBars', () => {
  it.each([
    [false, 'Playing'],
    [true, 'Paused'],
  ])('says whether it moves: paused %s', (paused, name) => {
    render(PlayingBars, { paused });

    const bars = screen.getByRole('img', { name });
    expect(bars.hasAttribute('data-paused')).toBe(paused);
  });
});

describe('TrackIndex', () => {
  it('shows the number and a play sign for the hover', () => {
    const { container } = render(TrackIndex, { number: '7' });

    expect(container.textContent?.trim()).toBe('7');
    expect(container.querySelector('.track-index-play')).toBeTruthy();
    expect(screen.queryByRole('img')).toBeNull();
  });

  it('shows bars in place of the number for the current song', () => {
    const { container } = render(TrackIndex, { number: '7', current: 'playing' });

    expect(screen.getByRole('img', { name: 'Playing' })).toBeTruthy();
    expect(container.textContent).not.toContain('7');
  });

  it('offers no play sign for a song that cannot play', () => {
    const { container } = render(TrackIndex, { number: '7', playable: false });

    expect(container.querySelector('.track-index-play')).toBeNull();
  });
});

describe('RowActions', () => {
  it('holds the buttons of a row, where the keyboard still reaches them', () => {
    render(RowActions, { children: snippet('<button>Add</button>') });

    expect(screen.getByRole('button', { name: 'Add' }).parentElement?.className).toBe('row-actions');
  });
});
