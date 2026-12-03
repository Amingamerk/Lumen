import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { HitRow } from '../ipc';
import HitList from './HitList.svelte';

function hit(overrides: Partial<HitRow> & Pick<HitRow, 'id' | 'kind' | 'title'>): HitRow {
  return { by: [], detail: null, hasArt: false, openable: true, ...overrides };
}

describe('HitList', () => {
  it('shows each hit title and its detail line', () => {
    const hits = [
      hit({ id: 'a1', kind: 'album', title: 'Night Market', by: ['Ada Brook'], detail: '2021' }),
      hit({ id: 'r1', kind: 'artist', title: 'Ada Brook' }),
    ];
    render(HitList, { props: { hits, labelledby: 'results', onopen: () => {} } });

    expect(screen.getByText('Night Market')).toBeTruthy();
    expect(screen.getByText('Album · Ada Brook · 2021')).toBeTruthy();
    expect(screen.getByText('Ada Brook')).toBeTruthy();
    expect(screen.getByText('Artist')).toBeTruthy();
    expect(screen.getAllByRole('listitem')).toHaveLength(2);
  });

  it('opens an openable hit when its open action is used', async () => {
    const onopen = vi.fn();
    const hits = [hit({ id: 'a1', kind: 'album', title: 'Night Market', openable: true })];
    render(HitList, { props: { hits, labelledby: 'results', onopen } });

    await fireEvent.click(screen.getByRole('button', { name: 'Open Night Market' }));

    expect(onopen).toHaveBeenCalledWith(hits[0]);
  });

  it('does not show an open action for a hit that cannot be opened', () => {
    const hits = [hit({ id: 'p1', kind: 'playlist', title: 'Closed Mix', openable: false })];
    render(HitList, { props: { hits, labelledby: 'results', onopen: () => {} } });

    expect(screen.getByText('Closed Mix')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Open Closed Mix' })).toBeNull();
  });
});
