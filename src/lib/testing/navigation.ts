import { fireEvent, screen, within } from '@testing-library/svelte';

/** Opens Search as a user does from another page: Enter in the top bar's field. */
export const showSearch = () =>
  fireEvent.submit(within(screen.getByRole('banner')).getByRole('search'));

/** What the heading of the page `name` reads. Home greets instead of naming itself. */
export function titled(name: string): RegExp {
  return name === 'Home' ? /^Good (morning|afternoon|evening)$/ : new RegExp(`^${name}$`);
}
