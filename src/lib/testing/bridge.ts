// Fake Bridge implementation for testing, composed from domain slices.
import type { Bridge } from '../ipc';
import { attachPart, createFakeContext } from './fakeContext';
import { createFakeLibrary } from './fakeLibrary';
import { createFakeNavigation } from './fakeNavigation';
import { createFakePlayer } from './fakePlayer';
import { createFakeSearch } from './fakeSearch';
import { createFakeServices } from './fakeServices';
import { createFakeSystem } from './fakeSystem';

/** Records what the UI asks for and, unless told not to, answers like Rust does. */
export function fakeBridge({ announce = true } = {}) {
  const ctx = createFakeContext();
  let leaveDeletedPlaylist: (id: string) => void = () => {};

  const library = createFakeLibrary(ctx, {
    onPlaylistDeleted: (id) => leaveDeletedPlaylist(id),
  });
  const navigation = createFakeNavigation(ctx, {
    announce,
    hasPlaylist: (id) => library.lists.some((list) => list.id === id),
  });
  leaveDeletedPlaylist = navigation.leaveDeletedPlaylist;

  const player = createFakePlayer(ctx);
  const search = createFakeSearch(ctx);
  const services = createFakeServices(ctx);
  const system = createFakeSystem(ctx);

  const composed = attachPart(
    attachPart(
      attachPart(
        attachPart(
          attachPart(
            attachPart(
              attachPart(
                {
                  get allListeners() {
                    return (
                      navigation.part.listeners +
                      player.playerListeners +
                      library.libraryListeners +
                      library.playlistListeners +
                      search.searchListeners +
                      services.accountListeners +
                      services.youtubeListeners +
                      services.soundcloudListeners +
                      services.spotifyPlaybackListeners +
                      services.spotifyWebPlaybackListeners +
                      services.importListeners +
                      system.miniPlayerListeners +
                      system.systemListeners
                    );
                  },
                },
                ctx,
              ),
              navigation.part,
            ),
            player,
          ),
          library,
        ),
        search,
      ),
      services,
    ),
    system,
  );

  // Compile-time check that the composed fake satisfies the full Bridge contract.
  const bridge: typeof composed & Bridge = composed;
  return bridge;
}
