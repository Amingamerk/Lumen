import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import type { ReviewRow } from '../ipc';
import { appStores, fakeBridge, tracks } from '../testing';
import ReviewMatches from './ReviewMatches.svelte';

function reviewRow(overrides: Partial<ReviewRow> = {}): ReviewRow {
  const [track] = tracks();
  return {
    track: { ...track, id: 's1', title: 'Harbor Lights', artists: ['Mira Sol'], durationMs: 201_000 },
    candidate: {
      source: 'youtube',
      video: 'vid-1',
      title: 'Harbor Lights (Official)',
      artists: ['Mira Sol'],
      durationMs: 201_000,
    },
    ...overrides,
  };
}

function open(rows: ReviewRow[] = [reviewRow()]) {
  const bridge = fakeBridge();
  bridge.review = rows;
  const { spotify } = appStores(bridge);
  render(ReviewMatches, { props: { spotify } });
  return { bridge, spotify };
}

describe('ReviewMatches', () => {
  it('shows an empty state when there are no matches to review', async () => {
    open([]);

    expect(await screen.findByText('Nothing to review')).toBeTruthy();
  });

  it('shows a review row with track and candidate details', async () => {
    open([reviewRow()]);

    expect(await screen.findByText('Harbor Lights')).toBeTruthy();
    expect(screen.getByText('Harbor Lights (Official)')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Accept the match for Harbor Lights' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Play the match for Harbor Lights' })).toBeTruthy();
  });

  it('accepts the suggested match for a track', async () => {
    const { bridge } = open([reviewRow()]);

    await screen.findByRole('button', { name: 'Accept the match for Harbor Lights' });
    await fireEvent.click(screen.getByRole('button', { name: 'Accept the match for Harbor Lights' }));

    expect(bridge.commands.map(([name, ...args]) => [name, ...args])).toContainEqual([
      'acceptMatch',
      's1',
      'vid-1',
    ]);
  });

  it('keeps the Spotify version for a track', async () => {
    const { bridge } = open([reviewRow()]);

    await screen.findByRole('button', { name: 'Keep the Spotify version for Harbor Lights' });
    await fireEvent.click(
      screen.getByRole('button', { name: 'Keep the Spotify version for Harbor Lights' }),
    );

    expect(bridge.commands.map(([name, ...args]) => [name, ...args])).toContainEqual([
      'keepSpotifyMatch',
      's1',
    ]);
  });

  it('opens the replace dialog when a replacement is requested', async () => {
    open([reviewRow()]);

    await screen.findByRole('button', { name: 'Replace the match for Harbor Lights' });
    await fireEvent.click(screen.getByRole('button', { name: 'Replace the match for Harbor Lights' }));

    expect(await screen.findByRole('dialog', { name: 'Choose a song for “Harbor Lights”' })).toBeTruthy();
  });

  it('shows no match found and no accept action when a row has no candidate', async () => {
    open([reviewRow({ candidate: null })]);

    expect(await screen.findByText('No match found')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Accept the match for Harbor Lights' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Play the match for Harbor Lights' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Find a song for Harbor Lights' })).toBeTruthy();
  });
});
