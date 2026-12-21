//! The import of the likes and playlists: started by the user, one request at a
//! time through the gate, stopped by anything that goes wrong, and taken up
//! again where it was when the user asks. An update (`update.rs`) asks only for
//! what is new since.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::service::{Got, Want};
use super::{SoundCloud, StreamFault};
use crate::catalog::SourceKind;
use crate::library::{Library, LibraryError, QueuedSoundcloudPlaylist, SoundcloudImport};
use crate::secrets::SecretStore;
use crate::sources::import::{
    BUSY, GIVEN_UP, Mode, NOT_IMPORTED_HERE, PullRefused, UNFINISHED_IMPORT, UpdateRun, pullable,
};
use crate::sources::youtube::{GateClock, Transport};
pub use crate::sources::{ImportState, ImportStatus, PlaylistProgress};

mod update;

/// Songs asked for by id in one request, as many as the web API takes.
const SONGS_PER_REQUEST: usize = 50;
/// Pages of one list after which it is taken to have no end.
const MAX_PAGES: usize = 500;
/// Unreadable replies after which a playlist is left out.
const MAX_PLAYLIST_TRIES: usize = 3;
/// Empty replies for several songs that a song asked alone proves wrong, after
/// which a run stops.
const MAX_WRONG_REPLIES: usize = 3;
/// Said when a queued playlist names no playlist SoundCloud could have.
const UNREADABLE_PLAYLIST_ID: &str =
    "Lumen could not read the id of a SoundCloud playlist, so it was left out";
/// Songs in a row that turn out removed when asked alone, after which a run
/// stops; the next run goes on. Keeps a server that answers everything with
/// nothing from drawing one request a second for a whole library.
const MAX_GONE_IN_A_ROW: usize = 20;

const UNSAVED: &str = "Lumen could not save the songs in its library";

type Announce = Box<dyn Fn(ImportStatus) + Send + Sync>;
type Wrote = Box<dyn Fn(&str) + Send + Sync>;

pub struct Import<S, T, C> {
    account: Arc<SoundCloud<S, T, C>>,
    library: Arc<Library>,
    announce: Announce,
    wrote_playlist: Wrote,
    inner: Mutex<Inner>,
}

struct Inner {
    revision: u64,
    /// Rises when a run starts or is given up, so an older one stores nothing.
    generation: u64,
    running: bool,
    state: ImportState,
    update: UpdateRun,
}

impl<S, T, C> Import<S, T, C>
where
    S: SecretStore + Send + Sync,
    T: Transport,
    C: GateClock + Clone,
{
    /// Sends nothing.
    pub fn new(
        account: Arc<SoundCloud<S, T, C>>,
        library: Arc<Library>,
        announce: impl Fn(ImportStatus) + Send + Sync + 'static,
    ) -> Self {
        let unfinished = matches!(
            library.soundcloud_import(),
            Ok(Some(SoundcloudImport {
                finished: false,
                ..
            }))
        );
        Self {
            account,
            library,
            announce: Box::new(announce),
            wrote_playlist: Box::new(|_| {}),
            inner: Mutex::new(Inner {
                revision: 0,
                generation: 0,
                running: false,
                state: if unfinished {
                    ImportState::Paused
                } else {
                    ImportState::Idle
                },
                update: UpdateRun::default(),
            }),
        }
    }

    /// Told the id of every playlist the import writes.
    pub fn on_playlist(mut self, wrote: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.wrote_playlist = Box::new(wrote);
        self
    }

    pub fn status(&self) -> ImportStatus {
        self.snapshot(&self.lock())
    }

    /// Whether an update may start by itself: something is imported, nothing
    /// runs, and the sign-in works and is not cooling down or paused.
    pub fn can_update_quietly(&self) -> bool {
        self.status().updatable && self.account.ready_login().is_ok()
    }

    /// Takes up the unfinished import, or starts a new one, and runs it until it
    /// is done or something stops it. Does nothing while one runs.
    pub async fn run(&self) {
        let _ = self.go(Mode::Import).await;
    }

    /// Brings the library in step with what has changed since the last import,
    /// for the same account, and goes on as [`Self::run`] does.
    pub async fn update(&self) {
        let _ = self.go(Mode::Update).await;
    }

    /// Reads the playlist `local` that was imported from SoundCloud again,
    /// through the same paced requests as an update, and adds the songs it does
    /// not hold. Nothing is ever taken out. The error is the text to show.
    pub async fn pull_playlist(&self, local: &str) -> Result<(), String> {
        let playlist = pullable(&self.library, SourceKind::SoundCloud, local).map_err(
            |refused| match refused {
                PullRefused::NotImported => NOT_IMPORTED_HERE.to_owned(),
                PullRefused::Library(error) => unsaved(&error),
            },
        )?;
        // Refused here, before the state shown to the user is touched.
        let last = self.library.soundcloud_import().map_err(|e| unsaved(&e))?;
        if last.is_some_and(|last| !last.finished) {
            return Err(UNFINISHED_IMPORT.to_owned());
        }
        self.go(Mode::Pull(local.to_owned(), playlist)).await
    }

    async fn go(&self, mode: Mode) -> Result<(), String> {
        let generation = {
            let mut inner = self.lock();
            if inner.running {
                return Err(BUSY.to_owned());
            }
            inner.running = true;
            inner.generation += 1;
            // Going on with what an update left unfinished is still that update.
            let unfinished = matches!(
                self.library.soundcloud_import(),
                Ok(Some(SoundcloudImport {
                    finished: false,
                    ..
                }))
            );
            if !(inner.update.on && unfinished) {
                inner.update = UpdateRun::new(mode.is_update());
            }
            self.change(&mut inner, ImportState::Importing);
            inner.generation
        };
        let outcome = match &mode {
            Mode::Import => self.drive(generation).await,
            Mode::Update => self.bring_up_to_date(generation).await,
            Mode::Pull(local, playlist) => self.pull(generation, local, playlist).await,
        };
        let mut inner = self.lock();
        // Given up meanwhile.
        if inner.generation != generation {
            return Err(GIVEN_UP.to_owned());
        }
        inner.running = false;
        let state = match &outcome {
            Ok(()) => ImportState::Done,
            Err(message) => ImportState::Stopped {
                message: message.clone(),
            },
        };
        self.change(&mut inner, state);
        outcome
    }

    /// Gives up on the import. What it put in the library stays.
    pub fn cancel(&self) {
        let mut inner = self.lock();
        inner.generation += 1;
        inner.running = false;
        let state = match self.library.end_soundcloud_import() {
            Ok(()) => ImportState::Idle,
            Err(error) => ImportState::Stopped {
                message: unsaved(&error),
            },
        };
        self.change(&mut inner, state);
    }

    /// Reads until nothing is left. The error is the text to show.
    async fn drive(&self, generation: u64) -> Result<(), String> {
        let wanted = || self.lock().generation == generation;
        let (login, user) = self.account.account(wanted).await.map_err(why)?;
        let import = self.keep(generation, |library| library.begin_soundcloud_import(user))?;
        self.read_queue(generation, login, import).await
    }

    /// Reads what `import` still has to, from the sign-in of `login`.
    async fn read_queue(
        &self,
        generation: u64,
        login: u64,
        mut import: SoundcloudImport,
    ) -> Result<(), String> {
        let wanted = || self.lock().generation == generation;
        // How many songs are still to be asked for one at a time, after an empty
        // reply for them together.
        let mut alone = 0;
        let mut wrong_replies = 0;
        let mut gone_in_a_row = 0;
        while !import.finished {
            if gone_in_a_row == MAX_GONE_IN_A_ROW {
                return Err(why(StreamFault::Unexpected));
            }
            if wrong_replies == MAX_WRONG_REPLIES {
                return Err(why(StreamFault::Unexpected));
            }
            let songs = if alone > 0 { 1 } else { SONGS_PER_REQUEST };
            let next = self.want(&import, songs).map_err(|e| unsaved(&e))?;
            if let Some((_, Some(queued))) = &next
                && !queued.opened
                && queued.playlist.soundcloud_id.parse::<u64>().is_err()
            {
                // Taken off the queue, so the next run goes on without it.
                let id = &queued.playlist.soundcloud_id;
                self.keep(generation, |library| {
                    library.drop_soundcloud_playlist(id, &import)
                })?;
                tracing::warn!("a queued SoundCloud playlist has an id that is no number");
                return Err(UNREADABLE_PLAYLIST_ID.to_owned());
            }
            let Some((want, playlist)) = next else {
                return self.keep(generation, Library::end_soundcloud_import);
            };
            import = match self.account.read(login, &want, wanted).await {
                Ok(got) => {
                    if let Got::Songs(reply) = &got
                        && alone > 0
                    {
                        if reply.gone.is_empty() {
                            // It is there, so the empty reply was wrong.
                            alone = 0;
                            wrong_replies += 1;
                            gone_in_a_row = 0;
                        } else {
                            alone -= 1;
                            gone_in_a_row += 1;
                        }
                    }
                    self.store(generation, &import, &want, playlist, got)?
                }
                // All of them may be gone: each asked alone tells.
                Err(StreamFault::NoSongs) => {
                    if let Want::Songs(asked) = &want {
                        alone = asked.len();
                    }
                    import
                }
                Err(fault) => {
                    let Some(queued) = playlist else {
                        return Err(why(fault));
                    };
                    // Only a playlist left out lets the run go on.
                    alone = 0;
                    self.skip(generation, &import, &queued, fault)?
                }
            };
        }
        Ok(())
    }

    /// What the import still has to read, and the playlist it is for. Asks for
    /// up to `songs` songs at once.
    fn want(
        &self,
        import: &SoundcloudImport,
        songs: usize,
    ) -> Result<Option<(Want, Option<QueuedSoundcloudPlaylist>)>, LibraryError> {
        let (user, next) = (import.user_id, import.next_page.clone());
        if !import.liked_done {
            return Ok(Some((Want::Likes { user, next }, None)));
        }
        if !import.list_done {
            return Ok(Some((Want::Playlists { user, next }, None)));
        }
        let Some(queued) = self.library.next_soundcloud_playlist()? else {
            return Ok(None);
        };
        let id = &queued.playlist.soundcloud_id;
        let want = if queued.opened {
            Want::Songs(self.library.missing_soundcloud_songs(id, songs)?)
        } else {
            // The list gave it as a number.
            // One that is no number is refused before it is asked for.
            let Ok(id) = id.parse() else {
                return Ok(Some((Want::Songs(Vec::new()), Some(queued))));
            };
            Want::Playlist(id)
        };
        Ok(Some((want, Some(queued))))
    }

    /// Stores a reply and the progress after it.
    fn store(
        &self,
        generation: u64,
        import: &SoundcloudImport,
        want: &Want,
        playlist: Option<QueuedSoundcloudPlaylist>,
        got: Got,
    ) -> Result<SoundcloudImport, String> {
        let id = playlist.map(|queued| queued.playlist.soundcloud_id);
        match (got, want, id) {
            (Got::Likes(page), ..) => {
                let after = turned(import, page.next)?;
                let songs: Vec<_> = (import.read..).zip(page.songs).collect();
                let after = SoundcloudImport {
                    read: import.read + songs.len(),
                    liked_done: after.next_page.is_none(),
                    // The list of playlists starts its own pages.
                    pages: after.next_page.as_ref().map_or(0, |_| after.pages),
                    ..after
                };
                self.keep(generation, |library| {
                    library.store_soundcloud_likes(&songs, &after)
                })
            }
            (Got::Playlists(page), ..) => {
                let after = turned(import, page.next)?;
                let after = SoundcloudImport {
                    list_done: after.next_page.is_none(),
                    ..after
                };
                let found: Vec<_> = (import.found..).zip(page.playlists).collect();
                self.keep(generation, |library| {
                    library.store_soundcloud_list(&found, &after)
                })
            }
            (Got::Playlist(contents), _, Some(id)) => self.wrote(generation, |library| {
                library.open_soundcloud_playlist(&id, &contents.ids, &contents.songs, import)
            }),
            (Got::Songs(got), Want::Songs(asked), Some(id)) => self.wrote(generation, |library| {
                library.fill_soundcloud_playlist(&id, asked, &got.songs, &got.gone, import)
            }),
            _ => Err(why(StreamFault::Unexpected)),
        }
    }

    /// Leaves out a playlist that is not there, or whose replies stay
    /// unreadable. Anything else stops the import.
    fn skip(
        &self,
        generation: u64,
        import: &SoundcloudImport,
        queued: &QueuedSoundcloudPlaylist,
        fault: StreamFault,
    ) -> Result<SoundcloudImport, String> {
        let id = &queued.playlist.soundcloud_id;
        let drop = match fault {
            StreamFault::Barred(_) => true,
            StreamFault::Unexpected => {
                let tries =
                    self.keep(generation, |library| library.fail_soundcloud_playlist(id))?;
                tries >= MAX_PLAYLIST_TRIES
            }
            _ => false,
        };
        if !drop {
            return Err(why(fault));
        }
        self.keep(generation, |library| {
            library.drop_soundcloud_playlist(id, import)
        })
    }

    /// Changes the library, unless the run has been given up.
    fn keep<R>(
        &self,
        generation: u64,
        change: impl FnOnce(&Library) -> Result<R, LibraryError>,
    ) -> Result<R, String> {
        let mut inner = self.lock();
        if inner.generation != generation {
            return Err(why(StreamFault::Superseded));
        }
        let kept = change(&self.library).map_err(|error| unsaved(&error))?;
        self.change(&mut inner, ImportState::Importing);
        Ok(kept)
    }

    /// Like [`Self::keep`], for a change that may complete a playlist.
    fn wrote(
        &self,
        generation: u64,
        change: impl FnOnce(&Library) -> Result<(SoundcloudImport, Option<String>), LibraryError>,
    ) -> Result<SoundcloudImport, String> {
        let (after, wrote) = self.keep(generation, change)?;
        if let Some(id) = wrote {
            let told = self.lock().update.wrote(&self.library, &id);
            if told {
                (self.wrote_playlist)(&id);
            }
        }
        Ok(after)
    }

    /// Announced under the lock, so events leave in the order of their revisions.
    fn change(&self, inner: &mut Inner, state: ImportState) {
        inner.state = state;
        inner.revision += 1;
        (self.announce)(self.snapshot(inner));
    }

    fn snapshot(&self, inner: &Inner) -> ImportStatus {
        let import = self.library.soundcloud_import().ok().flatten();
        let read = import.as_ref().map_or(0, |import| import.read);
        let imported = self.library.soundcloud_count().unwrap_or(0);
        let finished = import.as_ref().is_none_or(|import| import.finished);
        let has_data = imported > 0
            || self
                .library
                .has_imported_playlists(SourceKind::SoundCloud)
                .unwrap_or(false)
            || import.as_ref().is_some_and(|import| import.liked_done);
        ImportStatus {
            revision: inner.revision,
            state: inner.state.clone(),
            imported,
            read,
            update: inner.update.on,
            updatable: !inner.running && finished && has_data,
            changes: (inner.update.on && inner.state == ImportState::Done)
                .then(|| inner.update.changes()),
            // An update's own playlists are known once they are queued.
            playlists: import
                .filter(|import| import.list_done && (!inner.update.on || inner.update.queued))
                .map(|import| {
                    let queued = self.library.soundcloud_queued().unwrap_or(0);
                    PlaylistProgress {
                        done: import.found.saturating_sub(queued),
                        total: import.found,
                    }
                }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The progress after a page that names `next`. A list that does not move on, or
/// has no end, stops the import.
fn turned(import: &SoundcloudImport, next: Option<String>) -> Result<SoundcloudImport, String> {
    let pages = import.pages + 1;
    if next.is_some() && (next == import.next_page || pages >= MAX_PAGES) {
        return Err(why(StreamFault::Unexpected));
    }
    Ok(SoundcloudImport {
        next_page: next,
        pages,
        ..import.clone()
    })
}

/// The fixed text for why a request gave nothing.
fn why(fault: StreamFault) -> String {
    match fault {
        // While the run is current, only a new sign-in replaces its requests.
        StreamFault::Superseded => "the SoundCloud sign-in changed".to_owned(),
        other => other.to_string(),
    }
}

fn unsaved(error: &LibraryError) -> String {
    tracing::warn!("could not store the SoundCloud import: {error}");
    UNSAVED.to_owned()
}

#[cfg(test)]
mod tests;

impl<S, T, C> crate::sources::background::Quiet for Import<S, T, C>
where
    S: SecretStore + Send + Sync,
    T: Transport,
    C: GateClock + Clone,
{
    fn ready(&self) -> bool {
        self.can_update_quietly()
    }

    fn update(&self) -> impl std::future::Future<Output = ()> + Send {
        crate::sources::youtube::in_background(Self::update(self))
    }
}
