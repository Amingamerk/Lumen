import { describe, expect, it } from 'vitest';
import { MenuState } from './components/ui/menu.svelte';
import { SOURCE_NAMES } from './sources';
import { tracks } from './testing';
import { buildTrackMenuItems } from './trackMenu';

const both = tracks()[1];
const labels = (items: { label: string }[]) => items.map((item) => item.label);

describe('buildTrackMenuItems', () => {
  it('offers "Play on" only to a list that plays on the source chosen', () => {
    const honoured = buildTrackMenuItems({ track: both, onplay: () => {} });
    const ignored = buildTrackMenuItems({ track: both });

    expect(labels(honoured)).toEqual([`Play on ${SOURCE_NAMES.spotify}`, `Play on ${SOURCE_NAMES.youtube}`]);
    expect(labels(ignored)).toEqual([]);
  });

  it('says what the remove item removes from', () => {
    const track = tracks()[0];

    expect(labels(buildTrackMenuItems({ track, onremove: () => {} }))).toEqual(['Remove from playlist']);
    expect(
      labels(buildTrackMenuItems({ track, onremove: () => {}, removeLabel: 'Remove from queue' })),
    ).toEqual(['Remove from queue']);
  });
});

describe('MenuState', () => {
  it('does not open a menu with nothing in it', () => {
    const menu = new MenuState();
    const event = new MouseEvent('contextmenu', { cancelable: true });

    menu.show(event, 'Nothing', []);

    expect(menu.open).toBeNull();
    expect(event.defaultPrevented).toBe(true);
  });
});
