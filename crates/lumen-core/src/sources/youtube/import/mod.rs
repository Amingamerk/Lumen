//! The import of the liked songs and the library's playlists: started by the
//! user, one request at a time through the gate, stopped by anything that goes
//! wrong, and taken up again where it was when the user asks. An update
//! (`update.rs`) asks only for what is new since.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use self::requests::{Got, LIKED, Want};
use super::account::Generation;
use super::client::Continuation;
use super::gate::{GateClock, GateError};
use super::service::{ServiceError, YouTube};
use super::transport::Transport;
use crate::catalog::SourceKind;
use crate::library::{Library, LibraryError, YoutubeImport};
use crate::secrets::SecretStore;
use crate::sources::import::{
    BUSY, GIVEN_UP, Mode, NOT_IMPORTED_HERE, PullRefused, UNFINISHED_IMPORT, UpdateRun, pullable,
};
use crate::sources::{ImportState, ImportStatus, PlaylistProgress};

mod pages;
mod requests;
mod update;

/// Pages of one list after which it is taken to have no end.
const MAX_PAGES: usize = 500;
/// Unreadable replies after which a playlist is left out.
const MAX_PLAYLIST_TRIES: usize = 3;
/// Unreadable replies after which the next try reads the list from its first
/// page, in case the way on it was given no longer works.
const REWIND_AFTER: usize = 2;
/// Waited between two pages, on top of the gate's spacing, plus up to
/// [`PAGE_SPREAD`] at random.
const PAGE_PAUSE: Duration = Duration::from_secs(1);
const PAGE_SPREAD: Duration = Duration::from_secs(1);

const UNSAVED: &str = "Lumen could not save the songs in its library";

type Announce = Box<dyn Fn(ImportStatus) + Send + Sync>;
type Wrote = Box<dyn Fn(&str) + Send + Sync>;

pub struct Import<S, T, C> {
    account: Arc<YouTube<S, T, C>>,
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

impl<S: SecretStore, T: Transport, C: GateClock> Import<S, T, C> {
    /// Sends nothing.
    pub fn new(
        account: Arc<YouTube<S, T, C>>,
        library: Arc<Library>,
        announce: impl Fn(ImportStatus) + Send + Sync + 'static,
    ) -> Self {
        let unfinished = matches!(
            library.youtube_import(),
            Ok(Some(YoutubeImport {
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

    /// Reads the playlist `local` that was imported from YouTube Music again,
    /// through the same paced requests as an update, and adds the songs it does
    /// not hold. Nothing is ever taken out. The error is the text to show.
    pub async fn pull_playlist(&self, local: &str) -> Result<(), String> {
        let playlist =
            pullable(&self.library, SourceKind::YouTube, local).map_err(
                |refused| match refused {
                    PullRefused::NotImported => NOT_IMPORTED_HERE.to_owned(),
                    PullRefused::Library(error) => unsaved(&error),
                },
            )?;
        // Refused here, before the state shown to the user is touched.
        let last = self.library.youtube_import().map_err(|e| unsaved(&e))?;
        if last.is_some_and(|last| !last.finished) {
            return Err(UNFINISHED_IMPORT.to_owned());
        }
        self.account.ready_login().map_err(why)?;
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
                self.library.youtube_import(),
                Ok(Some(YoutubeImport {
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
        let state = match self.library.end_youtube_import() {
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
        let (signed_in, login) = self.account.ready_login().map_err(why)?;
        let mut import = self.keep(generation, |library| library.begin_youtube_import(&login))?;
        let mut rest = false;
        // Signed in anew since: it goes on only for the same account.
        if import.login != login {
            let owner = self
                .account
                .import_owner(signed_in, wanted)
                .await
                .map_err(why)?;
            import = self.keep(generation, |library| {
                library.take_up_youtube_import(&login, owner.as_deref())
            })?;
            rest = true;
        }
        self.read_on(generation, signed_in, import, rest).await
    }

    /// Reads what `import` still has to, from the sign-in of `signed_in`. With
    /// `rest`, a request has just been made.
    async fn read_on(
        &self,
        generation: u64,
        signed_in: Generation,
        mut import: YoutubeImport,
        mut rest: bool,
    ) -> Result<(), String> {
        let wanted = || self.lock().generation == generation;
        while !import.finished {
            let Some(want) = self.want(&import)? else {
                return self.keep(generation, Library::end_youtube_import);
            };
            if rest {
                self.account.gate().rest(PAGE_PAUSE, PAGE_SPREAD).await;
            }
            rest = true;
            import = match self.account.import_page(signed_in, &want, wanted).await {
                Ok(Some(got)) => self.store(generation, &import, &want, got)?,
                Ok(None) => self.leave_out(generation, &import, &want)?,
                Err(ServiceError::Unexpected) => self.stumble(generation, &import, &want)?,
                Err(error) => return Err(why(error)),
            };
        }
        Ok(())
    }

    /// What the import still has to read.
    fn want(&self, import: &YoutubeImport) -> Result<Option<Want>, String> {
        let from = import.next_page.as_deref().and_then(Continuation::read);
        if !import.liked_done {
            let list = LIKED.to_owned();
            return Ok(Some(Want::Songs { list, from }));
        }
        if !import.list_done {
            return Ok(Some(Want::Playlists { from }));
        }
        let next = self
            .library
            .next_youtube_playlist()
            .map_err(|error| unsaved(&error))?;
        Ok(next.map(|playlist| Want::Songs {
            list: playlist.youtube_id,
            from,
        }))
    }

    /// Stores a page and the progress after it.
    fn store(
        &self,
        generation: u64,
        import: &YoutubeImport,
        want: &Want,
        got: Got,
    ) -> Result<YoutubeImport, String> {
        match (got, want) {
            (Got::Songs(page), Want::Songs { list, .. }) => {
                let Some(after) = turned(import, page.next, page.owner) else {
                    return self.stumble(generation, import, want);
                };
                let last = after.next_page.is_none();
                if !import.liked_done {
                    let after = YoutubeImport {
                        liked_done: last,
                        ..after
                    };
                    return self.keep(generation, |library| {
                        library.store_youtube_likes(&page.entries, &after)
                    });
                }
                let (after, wrote) = self.keep(generation, |library| {
                    library.store_youtube_entries(list, &page.entries, last, &after)
                })?;
                if let Some(id) = wrote {
                    let told = self.lock().update.wrote(&self.library, &id);
                    if told {
                        (self.wrote_playlist)(&id);
                    }
                }
                Ok(after)
            }
            (Got::Playlists(page), Want::Playlists { .. }) => {
                let Some(after) = turned(import, page.next, page.owner) else {
                    return self.stumble(generation, import, want);
                };
                let after = YoutubeImport {
                    list_done: after.next_page.is_none(),
                    ..after
                };
                self.keep(generation, |library| {
                    library.store_youtube_list(&page.playlists, &after)
                })
            }
            _ => Err(why(ServiceError::Unexpected)),
        }
    }

    /// Leaves out a playlist that cannot be read. Its local copy stays.
    fn leave_out(
        &self,
        generation: u64,
        import: &YoutubeImport,
        want: &Want,
    ) -> Result<YoutubeImport, String> {
        let Want::Songs { list, .. } = want else {
            return Err(why(ServiceError::Unexpected));
        };
        let after = YoutubeImport {
            next_page: None,
            pages: 0,
            failures: 0,
            failed_page: None,
            ..import.clone()
        };
        self.keep(generation, |library| {
            library.drop_youtube_playlist(list, &after)
        })
    }

    /// An unreadable reply, or a list that does not move on or has no end. It
    /// stops the import, except that a playlist which stays so is left out.
    fn stumble(
        &self,
        generation: u64,
        import: &YoutubeImport,
        want: &Want,
    ) -> Result<YoutubeImport, String> {
        let failures = import.failures + 1;
        let playlist = import.liked_done && import.list_done;
        if playlist && failures >= MAX_PLAYLIST_TRIES {
            return self.leave_out(generation, import, want);
        }
        let after = YoutubeImport {
            failures,
            failed_page: import.failed_page.max(Some(import.pages)),
            ..import.clone()
        };
        let rewind = failures >= REWIND_AFTER && import.next_page.is_some();
        self.keep(generation, |library| {
            if rewind {
                library.rewind_youtube_list(&after)
            } else {
                library.keep_youtube_progress(&after)
            }
        })?;
        Err(why(ServiceError::Unexpected))
    }

    /// Changes the library, unless the run has been given up.
    fn keep<R>(
        &self,
        generation: u64,
        change: impl FnOnce(&Library) -> Result<R, LibraryError>,
    ) -> Result<R, String> {
        let mut inner = self.lock();
        if inner.generation != generation {
            return Err(why(GateError::Superseded.into()));
        }
        let kept = change(&self.library).map_err(|error| unsaved(&error))?;
        self.change(&mut inner, ImportState::Importing);
        Ok(kept)
    }

    /// Announced under the lock, so events leave in the order of their revisions.
    fn change(&self, inner: &mut Inner, state: ImportState) {
        inner.state = state;
        inner.revision += 1;
        (self.announce)(self.snapshot(inner));
    }

    fn snapshot(&self, inner: &Inner) -> ImportStatus {
        let import = self.library.youtube_import().ok().flatten();
        let read = import.as_ref().map_or(0, |import| import.read);
        let imported = self.library.youtube_count().unwrap_or(0);
        let finished = import.as_ref().is_none_or(|import| import.finished);
        let has_data = imported > 0
            || self
                .library
                .has_imported_playlists(SourceKind::YouTube)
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
                    let queued = self.library.youtube_queued().unwrap_or(0);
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

/// The progress after a page that names `next`. `None` for a list that does not
/// move on, or has no end.
fn turned(
    import: &YoutubeImport,
    next: Option<Continuation>,
    owner: Option<String>,
) -> Option<YoutubeImport> {
    let pages = import.pages + 1;
    let next_page = next.map(|next| next.stored());
    if next_page.is_some() && (next_page == import.next_page || pages >= MAX_PAGES) {
        return None;
    }
    let ended = next_page.is_none();
    // Only a list's end, or getting past the page that failed, clears the count:
    // pages before it, read again after a rewind, do not.
    let past = ended
        || import
            .failed_page
            .is_some_and(|failed| import.pages >= failed);
    Some(YoutubeImport {
        // The next list starts its own pages.
        pages: if ended { 0 } else { pages },
        failures: if past { 0 } else { import.failures },
        failed_page: if past { None } else { import.failed_page },
        owner: import.owner.clone().or(owner),
        next_page,
        ..import.clone()
    })
}

/// The fixed text for why a request gave nothing.
fn why(error: ServiceError) -> String {
    match error {
        // While the run is current, only a new sign-in replaces its requests.
        ServiceError::Gate(GateError::Superseded) => "the YouTube Music sign-in changed".to_owned(),
        other => other.to_string(),
    }
}

fn unsaved(error: &LibraryError) -> String {
    tracing::warn!("could not store the YouTube Music import: {error}");
    UNSAVED.to_owned()
}

#[cfg(test)]
mod tests;

impl<S, T, C> crate::sources::background::Quiet for Import<S, T, C>
where
    S: SecretStore + Send + Sync,
    T: Transport,
    C: GateClock,
{
    fn ready(&self) -> bool {
        self.can_update_quietly()
    }

    fn update(&self) -> impl std::future::Future<Output = ()> + Send {
        crate::sources::youtube::in_background(Self::update(self))
    }
}
