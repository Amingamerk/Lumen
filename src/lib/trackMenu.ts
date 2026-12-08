import SkipForwardIcon from 'phosphor-svelte/lib/SkipForwardIcon';
import ListPlusIcon from 'phosphor-svelte/lib/ListPlusIcon';
import PlusIcon from 'phosphor-svelte/lib/PlusIcon';
import BroadcastIcon from 'phosphor-svelte/lib/BroadcastIcon';
import HeartIcon from 'phosphor-svelte/lib/HeartIcon';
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
  /** What the remove item says; the default fits a playlist. */
  removeLabel?: string;
  /** Plays on one source. Only a list that honours the source passes it, else the "Play on" items are left out. */
  onplay?: (source: SourceKind) => void;
}

export function buildTrackMenuItems(opts: TrackMenuOptions): MenuItem[] {
  const { track, playable = true, connected = true, onqueue, onadd, radio, isLiked, onlike, onremove, removeLabel = 'Remove from playlist', onplay } = opts;
  const items: MenuItem[] = [];
  const choosable = playable ? playableSources(track, connected) : [];

  if (playable && onqueue) {
    items.push({
      label: 'Play next',
      Icon: SkipForwardIcon,
      onselect: () => onqueue('next', track.title),
    });
    items.push({
      label: 'Add to queue',
      Icon: ListPlusIcon,
      onselect: () => onqueue('last', track.title),
    });
  }

  if (playable && onplay && choosable.length > 1) {
    let first = true;
    for (const tag of choosable) {
      items.push({
        label: `Play on ${SOURCE_NAMES[tag.source]}`,
        Icon: MusicNotesIcon,
        onselect: () => onplay(tag.source),
        separated: first,
      });
      first = false;
    }
  }

  if (playable && radio) {
    items.push({
      label: `Start radio from ${track.title}`,
      Icon: BroadcastIcon,
      onselect: () => radio(track.id),
      separated: items.length === 0,
    });
  }

  if (onadd) {
    items.push({
      label: 'Add to playlist',
      Icon: PlusIcon,
      onselect: onadd,
      separated: items.length === 0,
    });
  }

  if (onremove) {
    items.push({
      label: removeLabel,
      Icon: XIcon,
      onselect: onremove,
      separated: items.length === 0,
    });
  }

  if (onlike !== undefined && isLiked !== undefined) {
    items.push({
      label: isLiked ? 'Unlike' : 'Like',
      Icon: HeartIcon,
      onselect: onlike,
      separated: items.length === 0,
    });
  }

  return items;
}
