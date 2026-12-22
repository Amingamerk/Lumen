//! The run through the pages still missing, each stored as it arrives.

use std::time::Duration;

use super::transport::Failure;
use super::{ImportState, SLOWED_DOWN, Spotify, unreadable, unreadable_session};
use crate::library::{LibraryError, QueuedPlaylist, SpotifyImport};
use crate::secrets::SecretStore;
use crate::sources::spotify::page::LikedPage;
use crate::sources::spotify::playlists::{Contents, ListPage};
use crate::sources::spotify::web::PAGE_SIZE;
use crate::sources::spotify::web::token_flow::Tokens;
use crate::sources::youtube::{GateClock, GateError, GateView, Transport, UNATTENDED_COOL_DOWNS};

/// Waited between two pages, on top of the gate's spacing, plus up to as much
/// again at random.
const PAGE_PAUSE: Duration = Duration::from_secs(1);
/// A playlist whose page has failed this often is passed over.
const MAX_PLAYLIST_TRIES: usize = 3;

/// The page to ask for next.
pub(super) enum Want {
    Liked(usize),
    List(usize),
    Entries(QueuedPlaylist),
}

/// The page that arrived.
pub(super) enum Got {
    Liked(LikedPage),
    List(ListPage),
    Entries(QueuedPlaylist, Contents),
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Spotify<S, T, C> {
    pub(super) async fn import(&self, generation: u64, tokens: &mut Tokens) {
        loop {
            let import = match self.pending() {
                Ok(Some(import)) => import,
                Ok(None) => return,
                Err(error) => {
                    self.show(generation, unreadable(&error));
                    return;
                }
            };
            let session = match self.session() {
                Ok(Some(session)) => session,
                Ok(None) => {
                    self.show(generation, ImportState::Expired);
                    return;
                }
                Err(error) => {
                    self.show(generation, unreadable_session(&error));
                    return;
                }
            };
            let want = match self.want(import) {
                Ok(Some(want)) => want,
                Ok(None) => return self.finish(generation),
                Err(error) => {
                    self.show(generation, unreadable(&error));
                    return;
                }
            };
            if !self.show(generation, ImportState::Importing) {
                return;
            }
            let asked = match &want {
                Want::Entries(queued) => Some(queued.clone()),
                Want::Liked(_) | Want::List(_) => None,
            };
            let page = self.next_page(generation, tokens, &session, want);
            match page.await {
                Ok(page) => {
                    if !self.keep(generation, import, page) {
                        return;
                    }
                    self.pause_between_pages().await;
                }
                Err(Failure::RateLimited | Failure::Gate(GateError::CoolingDown)) => {
                    if !self.wait_out_cooldown(generation).await {
                        return;
                    }
                }
                Err(Failure::Gate(GateError::Superseded)) => return,
                Err(Failure::Refused) => return self.expire(generation, session),
                Err(failure) => {
                    let given_up =
                        asked.filter(|queued| self.gives_up(generation, queued, failure));
                    let Some(queued) = given_up else {
                        return self.stop(generation, failure);
                    };
                    // Its local copy, if it has one, stays as it is.
                    let passed = Got::Entries(queued, Contents::Unavailable);
                    if !self.keep(generation, import, passed) {
                        return;
                    }
                    self.pause_between_pages().await;
                }
            }
        }
    }

    pub(super) async fn pause_between_pages(&self) {
        let jitter = self.clock.jitter() % 1_000;
        self.clock
            .sleep(PAGE_PAUSE + Duration::from_millis(jitter))
            .await;
    }

    /// Whether a playlist whose page failed like this is passed over, so that
    /// it does not hold up the ones after it. Counts the try.
    pub(super) fn gives_up(
        &self,
        generation: u64,
        queued: &QueuedPlaylist,
        failure: Failure,
    ) -> bool {
        match failure {
            Failure::Forbidden => true,
            Failure::BadPlaylist => {
                let inner = self.lock();
                inner.generation == generation
                    && self
                        .library
                        .fail_spotify_playlist(&queued.playlist.spotify_id)
                        .is_ok_and(|tries| tries >= MAX_PLAYLIST_TRIES)
            }
            _ => false,
        }
    }

    /// What an import still has to read, if anything.
    pub(super) fn want(&self, import: SpotifyImport) -> Result<Option<Want>, LibraryError> {
        Ok(if !import.liked_done {
            Some(Want::Liked(import.next_offset))
        } else if !import.list_done {
            Some(Want::List(import.list_offset))
        } else {
            self.library.next_spotify_playlist()?.map(Want::Entries)
        })
    }

    /// Stores a page and the progress after it. False when the run is over:
    /// replaced, failed or complete.
    pub(super) fn keep(&self, generation: u64, import: SpotifyImport, page: Got) -> bool {
        let mut inner = self.lock();
        if inner.generation != generation {
            return false;
        }
        let finished = match self.store(import, page) {
            Ok((finished, wrote)) => {
                if let Some(id) = wrote
                    && inner.update.wrote(&self.library, &id)
                {
                    (self.wrote_playlist)(&id);
                }
                finished
            }
            Err(error) => {
                tracing::warn!("could not store imported songs: {error}");
                let message = "Lumen could not save the songs in its library".to_owned();
                self.change(&mut inner, ImportState::Stopped { message });
                return false;
            }
        };
        if finished {
            // Matching may still have songs to look up with this session.
            self.release();
            self.change(&mut inner, ImportState::Done);
        } else {
            self.change(&mut inner, ImportState::Importing);
        }
        !finished
    }

    /// Says whether the import is now complete, and which playlist the page
    /// completed.
    ///
    /// Spotify pages by offset, newest like first. A list that changes while it
    /// is read shifts the later pages: an addition repeats an item, and a
    /// removal can make one be skipped until the next import.
    pub(super) fn store(
        &self,
        import: SpotifyImport,
        page: Got,
    ) -> Result<(bool, Option<String>), LibraryError> {
        match page {
            Got::Liked(page) => {
                let next_offset = import.next_offset + page.returned;
                let total = page.total.or(import.total);
                let songs = placed(import.next_offset, page.songs);
                let after = SpotifyImport {
                    next_offset,
                    total,
                    liked_done: last_page(page.returned, next_offset, total),
                    ..import
                };
                self.library.store_spotify_page(&songs, after)?;
                Ok((false, None))
            }
            Got::List(page) => {
                let list_offset = import.list_offset + page.returned;
                let after = SpotifyImport {
                    list_offset,
                    list_done: last_page(page.returned, list_offset, page.total),
                    ..import
                };
                let found = placed(import.list_offset, page.playlists);
                let stored = self.library.store_spotify_list(&found, after)?;
                Ok((stored.finished, None))
            }
            Got::Entries(queued, Contents::Unavailable) => {
                let id = &queued.playlist.spotify_id;
                let stored = self.library.drop_spotify_playlist(id, import)?;
                Ok((stored.finished, None))
            }
            Got::Entries(
                mut queued,
                Contents::Page {
                    total,
                    returned,
                    songs,
                },
            ) => {
                let songs = placed(queued.next_offset, songs);
                queued.next_offset += returned;
                let complete = last_page(returned, queued.next_offset, Some(total));
                let (stored, wrote) = self
                    .library
                    .store_spotify_entries(&queued, &songs, complete, import)?;
                Ok((stored.finished, wrote))
            }
        }
    }

    /// Closes an import that has nothing left to read.
    pub(super) fn finish(&self, generation: u64) {
        let mut inner = self.lock();
        if inner.generation != generation {
            return;
        }
        if let Err(error) = self.library.end_spotify_import() {
            self.change(&mut inner, unreadable(&error));
            return;
        }
        self.release();
        self.change(&mut inner, ImportState::Done);
    }

    /// Waits until the gate's cool-down has passed. False when the import cannot
    /// go on, also because this run has come to too many cool-downs.
    pub(super) async fn wait_out_cooldown(&self, generation: u64) -> bool {
        if matches!(self.gate.view(), GateView::CoolingDown { .. }) {
            let cool_downs = {
                let mut inner = self.lock();
                inner.cool_downs += 1;
                inner.cool_downs
            };
            if cool_downs >= UNATTENDED_COOL_DOWNS {
                let message = SLOWED_DOWN.to_owned();
                self.show(generation, ImportState::Stopped { message });
                return false;
            }
        }
        loop {
            match self.gate.view() {
                GateView::Ready => return self.lock().generation == generation,
                GateView::Paused { .. } => {
                    self.show(generation, ImportState::Paused);
                    return false;
                }
                GateView::CoolingDown { until_ms } => {
                    if !self.show(generation, ImportState::CoolingDown { until_ms }) {
                        return false;
                    }
                    self.gate.nap_until(until_ms).await;
                }
            }
        }
    }

    pub(super) fn stop(&self, generation: u64, failure: Failure) {
        // That Spotify changed is said even when this failure paused the gate.
        let paused =
            failure != Failure::Changed && matches!(self.gate.view(), GateView::Paused { .. });
        let state = if paused {
            ImportState::Paused
        } else {
            let message = failure.to_string();
            ImportState::Stopped { message }
        };
        self.show(generation, state);
    }
}

/// Each item with its place in the whole list, not just on its page.
pub(super) fn placed<T>(offset: usize, items: Vec<(usize, T)>) -> Vec<(usize, T)> {
    items
        .into_iter()
        .map(|(place, item)| (offset + place, item))
        .collect()
}

/// Whether the page that ends at `next_offset` was the last one.
pub(super) fn last_page(returned: usize, next_offset: usize, total: Option<usize>) -> bool {
    returned == 0 || total.map_or(returned < PAGE_SIZE, |total| next_offset >= total)
}
