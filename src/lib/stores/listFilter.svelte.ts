import { untrack } from 'svelte';
import { countLabel } from '../format';
import { ListFind, type Found, type Load } from './listFind.svelte';

/** How long the typing rests before the number of matches is read out. */
const SAY_AFTER_MS = 800;

interface Options {
  /** Which list the page shows. The box starts empty on another one. */
  list: () => string;
  /** Whether that list is there to search. */
  present: () => boolean;
  /** Reads whatever changes when the list does, so what is shown follows it. */
  follow: () => void;
  load: (list: string, text: string) => Load;
}

/**
 * The state of one page's filter box: what is typed into it and what that leaves
 * of the list. Make it while the page is being set up, as it uses effects.
 */
export class ListFilter {
  typed = $state('');
  /** A box in use stays, however short the list gets: taking it drops the focus. */
  focused = $state(false);
  /** The number of matches, in words, once the typing has stopped. */
  spoken = $state('');
  readonly #finder = new ListFind();
  readonly #wanted: () => string;
  readonly #found: () => Found | null;

  constructor({ list, present, follow, load }: Options) {
    const name = $derived.by(list);
    // Nothing is searched for once the list is gone: the page may stay a moment
    // longer, until it is told to leave.
    const wanted = $derived(present() ? this.typed.trim() : '');
    const found = $derived(wanted && this.#finder.found?.list === name ? this.#finder.found : null);
    this.#wanted = () => wanted;
    this.#found = () => found;

    $effect.pre(() => {
      void name;
      untrack(() => (this.typed = ''));
    });
    // Asked again when the list changes.
    $effect(() => {
      const [asked, text] = [name, wanted];
      follow();
      untrack(() => this.#finder.ask(asked, text, load(asked, text)));
    });
    $effect(() => {
      void wanted;
      const words = this.hits;
      this.spoken = '';
      if (!words) return;
      const timer = setTimeout(() => (this.spoken = words), SAY_AFTER_MS);
      return () => clearTimeout(timer);
    });
  }

  /** The text searched for, or nothing. */
  get wanted(): string {
    return this.#wanted();
  }

  /** What the filter left, or `null` while the whole list is to be shown. */
  get found(): Found | null {
    return this.#found();
  }

  /** How many matched, in words. */
  get hits(): string {
    const found = this.found;
    return found ? countLabel(found.tracks.total ?? 0, 'match', 'matches') : '';
  }
}
