//! The update of the last import: the liked songs from the newest until the
//! known ones, the list of playlists, and only the playlists that are new or
//! have another revision.

use std::collections::HashSet;

use super::import::{Got, Want, last_page};
use super::transport::Failure;
use super::{ImportState, Spotify, unreadable, unreadable_session};
use crate::catalog::{SourceKind, Track};
use crate::library::{ImportedPlaylist, LibraryError, SpotifyImport, SpotifyPlaylist};
use crate::secrets::SecretStore;
use crate::sources::import::{
    ACCOUNT_PAGES, KNOWN_TAIL, NO_IMPORT, NewLikes, OTHER_ACCOUNT, UNFINISHED_IMPORT, sort_listed,
};
use crate::sources::spotify::Session;
use crate::sources::spotify::web::token_flow::Tokens;
use crate::sources::youtube::{GateClock, GateError, Transport};

/// Playlists of the last import that have to be listed where its liked songs
/// cannot tell. One may well be followed by another account too.
const ACCOUNT_PLAYLISTS: usize = 2;
/// Pages of one list after which it is taken to have no end.
const MAX_PAGES: usize = 500;

/// Why an update goes no further.
enum End {
    /// The state has been said, or the run was given up.
    Said,
    Failed(&'static str),
    Library(LibraryError),
}

impl From<LibraryError> for End {
    fn from(error: LibraryError) -> Self {
        Self::Library(error)
    }
}

/// The update under way: what each of its requests goes with.
struct Run<'a> {
    generation: u64,
    tokens: &'a mut Tokens,
    session: Session,
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Spotify<S, T, C> {
    /// Reads what is new since the last import.
    pub(super) async fn bring_up_to_date(&self, generation: u64, tokens: &mut Tokens) {
        let end = match self.read_changes(generation, tokens).await {
            Ok(()) => return,
            Err(end) => end,
        };
        self.stopped_by(generation, end);
    }

    /// Reads one imported playlist again and adds the songs it has not seen:
    /// the liked songs and the list of playlists are not asked for.
    pub(super) async fn pull_one(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        local: &str,
        playlist: &ImportedPlaylist,
    ) {
        if let Err(end) = self.queue_one(generation, tokens, local, playlist).await {
            self.stopped_by(generation, end);
        }
    }

    async fn queue_one(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        local: &str,
        playlist: &ImportedPlaylist,
    ) -> Result<(), End> {
        let last = self.library.spotify_import()?;
        if last.is_some_and(|last| !last.finished) {
            return Err(End::Failed(UNFINISHED_IMPORT));
        }
        let last = self.finished_import(last)?;
        match self.session() {
            Ok(Some(_)) => {}
            Ok(None) => {
                self.show(generation, ImportState::Expired);
                return Err(End::Said);
            }
            Err(error) => {
                self.show(generation, unreadable_session(&error));
                return Err(End::Said);
            }
        }
        let queued = SpotifyPlaylist {
            spotify_id: playlist.remote_id.clone(),
            name: playlist.name.clone(),
            cover_url: playlist.cover_url.clone(),
            marker: playlist.marker.clone(),
        };
        {
            let mut inner = self.lock();
            if inner.generation != generation {
                return Err(End::Said);
            }
            inner.update.watch(&self.library, local);
            self.library.queue_spotify_update(&[queued], last)?;
            inner.update.queued = true;
            self.change(&mut inner, ImportState::Importing);
        }
        self.import(generation, tokens).await;
        Ok(())
    }

    /// The finished import an update or a pull goes on from: the last one, or,
    /// where none is recorded, one made up from the liked songs held.
    fn finished_import(&self, last: Option<SpotifyImport>) -> Result<SpotifyImport, LibraryError> {
        if let Some(last) = last {
            return Ok(last);
        }
        Ok(SpotifyImport {
            run: self
                .library
                .latest_likes_run(SourceKind::Spotify)?
                .unwrap_or(1),
            next_offset: 0,
            total: None,
            liked_done: true,
            list_offset: 0,
            list_done: true,
            found: 0,
            finished: true,
        })
    }

    /// Says why a run goes no further, unless it was given up.
    fn stopped_by(&self, generation: u64, end: End) {
        let state = match end {
            End::Said => return,
            End::Failed(message) => ImportState::Stopped {
                message: message.to_owned(),
            },
            End::Library(error) => unreadable(&error),
        };
        self.show(generation, state);
    }

    async fn read_changes(&self, generation: u64, tokens: &mut Tokens) -> Result<(), End> {
        let last = self.library.spotify_import()?;
        // Only playlists are left: that is what is gone on with.
        if last.is_some_and(|last| !last.finished && last.liked_done && last.list_done) {
            self.import(generation, tokens).await;
            return Ok(());
        }
        let kind = SourceKind::Spotify;
        let has_data = last.is_some_and(|last| last.liked_done)
            || self.library.spotify_count()? > 0
            || self.library.has_imported_playlists(kind)?;
        if !has_data || last.is_some_and(|last| !last.finished) {
            return Err(End::Failed(NO_IMPORT));
        }
        let recorded = last.is_some();
        let last = self.finished_import(last)?;
        let likes_run = self.library.likes_run(kind, last.run)?;
        let session = match self.session() {
            Ok(Some(session)) => session,
            Ok(None) => {
                self.show(generation, ImportState::Expired);
                return Err(End::Said);
            }
            Err(error) => {
                self.show(generation, unreadable_session(&error));
                return Err(End::Said);
            }
        };
        let mut run = Run {
            generation,
            tokens,
            session,
        };

        let had = self.library.import_like_count(kind, likes_run)?;
        let (likes, total) = self.new_likes(&mut run, last, likes_run, had).await?;
        let listed = self.listed(&mut run).await?;
        // With no record of the import, its songs have to tell the account.
        let unknown = !recorded && had > 0 && !likes.met_known;
        if unknown || !self.same_account(&likes, &listed, had)? {
            return Err(End::Failed(OTHER_ACCOUNT));
        }

        let (top, new) = likes.into_top();
        let (changed, refreshed) = {
            let mut inner = self.lock();
            if inner.generation != generation {
                return Err(End::Said);
            }
            if !top.is_empty() {
                self.library.add_spotify_likes(&top, likes_run)?;
            }
            inner.update.added(new);
            let sorted = sort_listed(&self.library, SourceKind::Spotify, listed)?;
            let sorted = inner.update.take(sorted);
            let after = SpotifyImport { total, ..last };
            self.library.queue_spotify_update(&sorted.0, after)?;
            inner.update.queued = true;
            self.change(&mut inner, ImportState::Importing);
            sorted
        };
        for id in refreshed {
            (self.wrote_playlist)(&id);
        }
        if changed.is_empty() {
            self.finish(generation);
        } else {
            self.pause_between_pages().await;
            self.import(generation, run.tokens).await;
        }
        Ok(())
    }

    /// Spotify's replies here name no account. Three liked songs of the last
    /// import in a row tell. Where fewer are left to read, its playlists have
    /// to, and where they cannot either, the update goes on: it only adds.
    fn same_account(
        &self,
        likes: &NewLikes<Track>,
        listed: &[SpotifyPlaylist],
        had: usize,
    ) -> Result<bool, LibraryError> {
        if had >= KNOWN_TAIL {
            if likes.ends_in_known() {
                return Ok(true);
            }
            // The whole list has been read. It may hold too few of the known
            // songs since some were unliked: then those left end it.
            let left = likes.known();
            if left == 0 || left >= KNOWN_TAIL || likes.known_at_end() < left {
                return Ok(false);
            }
        }
        self.playlists_allow(listed)
    }

    /// Whether enough playlists of the last import are listed, or it left too
    /// few to tell by.
    fn playlists_allow(&self, listed: &[SpotifyPlaylist]) -> Result<bool, LibraryError> {
        let mut shared = HashSet::new();
        for playlist in listed {
            let id = &playlist.spotify_id;
            if self
                .library
                .has_imported_playlist(SourceKind::Spotify, id)?
            {
                shared.insert(id);
            }
        }
        if shared.len() >= ACCOUNT_PLAYLISTS {
            return Ok(true);
        }
        let playlists = self.library.playlists_including_hidden()?;
        let imported = playlists
            .iter()
            .filter(|one| one.imported_from == Some(SourceKind::Spotify));
        Ok(imported.count() < ACCOUNT_PLAYLISTS)
    }

    /// The liked songs down to those the last import listed, and how many
    /// Spotify says there are now.
    async fn new_likes(
        &self,
        run: &mut Run<'_>,
        last: SpotifyImport,
        likes_run: u32,
        had: usize,
    ) -> Result<(NewLikes<Track>, Option<usize>), End> {
        let mut likes = NewLikes::start();
        let mut offset = 0;
        for page in 1.. {
            let Got::Liked(found) = self.ask(run, || Want::Liked(offset)).await? else {
                return Err(End::Failed("Spotify did not answer as expected"));
            };
            offset += found.returned;
            let total = found.total.or(last.total);
            let ends = last_page(found.returned, offset, total);
            let mut songs = Vec::with_capacity(found.songs.len());
            for (_, song) in found.songs {
                let Some(source) = song.sources.first() else {
                    continue;
                };
                let id = source.id.clone();
                let known = self
                    .library
                    .liked_by_import(SourceKind::Spotify, &id, likes_run)?;
                songs.push((id, song, known));
            }
            let done = likes.page(songs, ends);
            // A short page may end in fewer known songs than tell the account.
            if done && (ends || likes.known_at_end() >= had.min(KNOWN_TAIL)) {
                return Ok((likes, total));
            }
            // Where the last import listed enough songs, the read has to end
            // in them, within the first pages.
            let tells = had >= KNOWN_TAIL;
            let unmet = tells || had > 0 && !likes.met_known;
            if unmet && page >= ACCOUNT_PAGES {
                return Err(End::Failed(OTHER_ACCOUNT));
            }
            if page >= MAX_PAGES {
                break;
            }
            self.pause_between_pages().await;
        }
        Err(End::Failed("Spotify did not answer as expected"))
    }

    /// Every playlist of the library's list.
    async fn listed(&self, run: &mut Run<'_>) -> Result<Vec<SpotifyPlaylist>, End> {
        let mut listed = Vec::new();
        let mut offset = 0;
        for _ in 0..MAX_PAGES {
            self.pause_between_pages().await;
            let Got::List(found) = self.ask(run, || Want::List(offset)).await? else {
                return Err(End::Failed("Spotify did not answer as expected"));
            };
            offset += found.returned;
            listed.extend(found.playlists.into_iter().map(|(_, playlist)| playlist));
            if last_page(found.returned, offset, found.total) {
                return Ok(listed);
            }
        }
        Err(End::Failed("Spotify did not answer as expected"))
    }

    /// One page, waiting out a cool-down as an import does.
    async fn ask(&self, run: &mut Run<'_>, want: impl Fn() -> Want) -> Result<Got, End> {
        loop {
            if !self.show(run.generation, ImportState::Importing) {
                return Err(End::Said);
            }
            let page = self.next_page(run.generation, run.tokens, &run.session, want());
            match page.await {
                Ok(page) => return Ok(page),
                Err(Failure::RateLimited | Failure::Gate(GateError::CoolingDown)) => {
                    if !self.wait_out_cooldown(run.generation).await {
                        return Err(End::Said);
                    }
                }
                Err(Failure::Gate(GateError::Superseded)) => return Err(End::Said),
                Err(Failure::Refused) => {
                    self.expire(run.generation, run.session.clone());
                    return Err(End::Said);
                }
                Err(failure) => {
                    self.stop(run.generation, failure);
                    return Err(End::Said);
                }
            }
        }
    }
}
