import { fireEvent, screen, within } from '@testing-library/svelte';

/** Opens Search as a user does from another page: Enter in the top bar's field. */
export const showSearch = () =>
  fireEvent.submit(within(screen.getByRole('main')).getByRole('search'));
