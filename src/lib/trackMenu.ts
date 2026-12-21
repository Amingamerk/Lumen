import SkipForwardIcon from 'phosphor-svelte/lib/SkipForwardIcon';
import ListPlusIcon from 'phosphor-svelte/lib/ListPlusIcon';
import PlusIcon from 'phosphor-svelte/lib/PlusIcon';
import BroadcastIcon from 'phosphor-svelte/lib/BroadcastIcon';
import HeartIcon from 'phosphor-svelte/lib/HeartIcon';
import ArrowDownIcon from 'phosphor-svelte/lib/ArrowDownIcon';
import ArrowUpIcon from 'phosphor-svelte/lib/ArrowUpIcon';
import XIcon from 'phosphor-svelte/lib/XIcon';
import MusicNotesIcon from 'phosphor-svelte/lib/MusicNotesIcon';
import { playableSources, SOURCE_NAMES } from './sources';
import type { MenuItem } from './components/ui/menu.svelte';
import type { TrackRow, SourceKind } from './ipc';

export interface TrackMenuOptions {
  track: TrackRow;
  playable?: boolean;
  connected?: boolean;
  onqueue?: (placement: 'next' | 'last', title: string) => void;
  onadd?: () => void;
  radio?: (trackId: string) => void;
  isLiked?: boolean;
  onlike?: () => void;
  onremove?: () => void;
  /** Move the song one place up or down its playlist. Left out when it cannot move that way. */
  onmoveup?: () => void;
  onmovedown?: () => void;
  /** What the remove item says; the default fits a playlist. */
  removeLabel?: string;
  /** Plays on one source. Only a list that honours the source passes it, else the "Play on" items are left out. */
  onplay?: (source: SourceKind) => void;
}

export function buildTrackMenuItems(opts: TrackMenuOptions): MenuItem[] {
  const { track, playable = true, connected = true, onqueue, onadd, radio, isLiked, onlike, onremove, onmoveup, onmovedown, removeLabel = 'Remove from playlist', onplay } = opts;
  const items: MenuItem[] = [];
  const choosable = playable ? playableSources(track, connected) : [];

  const addGroup = (group: MenuItem[]) => {
    if (group.length === 0) return;
    if (items.length > 0) group[0] = { ...group[0], separated: true };
    items.push(...group);
  };

  if (playable && onqueue) {
    addGroup([
      {
        label: 'Play next',
        Icon: SkipForwardIcon,
        onselect: () => onqueue('next', track.title),
      },
      {
        label: 'Add to queue',
        Icon: ListPlusIcon,
        onselect: () => onqueue('last', track.title),
      },
    ]);
  }

  if (playable && onplay && choosable.length > 1) {
    addGroup(
      choosable.map((tag) => ({
        label: `Play on ${SOURCE_NAMES[tag.source]}`,
        Icon: MusicNotesIcon,
        onselect: () => onplay(tag.source),
      })),
    );
  }

  if (playable && radio) {
    addGroup([
      {
        label: `Start radio from ${track.title}`,
        Icon: BroadcastIcon,
        onselect: () => radio(track.id),
      },
    ]);
  }

  const libraryActions: MenuItem[] = [];
  if (onadd) {
    libraryActions.push({
      label: 'Add to playlist',
      Icon: PlusIcon,
      onselect: onadd,
    });
  }
  if (onmoveup) {
    libraryActions.push({ label: 'Move up', Icon: ArrowUpIcon, onselect: onmoveup });
  }
  if (onmovedown) {
    libraryActions.push({ label: 'Move down', Icon: ArrowDownIcon, onselect: onmovedown });
  }
  if (onremove) {
    libraryActions.push({
      label: removeLabel,
      Icon: XIcon,
      onselect: onremove,
    });
  }
  if (onlike !== undefined && isLiked !== undefined) {
    libraryActions.push({
      label: isLiked ? 'Unlike' : 'Like',
      Icon: HeartIcon,
      onselect: onlike,
    });
  }
  addGroup(libraryActions);

  return items;
}
