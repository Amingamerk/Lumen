//! The update of the last import: the liked songs from the newest until the
//! known ones, the list of playlists, and only the playlists that are new or
//! whose count of songs changed.

use super::requests::{Got, LIKED, Want};
use super::{Import, MAX_PAGES, PAGE_PAUSE, PAGE_SPREAD, unsaved, why};
use crate::catalog::SourceKind;
use crate::library::{
    ImportedPlaylist, Library, LibraryError, YoutubeEntry, YoutubeImport, YoutubePlaylist,
};
use crate::secrets::SecretStore;
use crate::sources::import::{
    ACCOUNT_PAGES, NO_IMPORT, NewLikes, OTHER_ACCOUNT, UNFINISHED_IMPORT, sort_listed,
};
use crate::sources::youtube::account::Generation;
use crate::sources::youtube::client::Continuation;
use crate::sources::youtube::gate::GateClock;
use crate::sources::youtube::service::ServiceError;
use crate::sources::youtube::transport::Transport;

impl<S: SecretStore, T: Transport, C: GateClock> Import<S, T, C> {
    /// Reads what is new since the last import. The error is the text to show.
    pub(super) async fn bring_up_to_date(&self, generation: u64) -> Result<(), String> {
        let last = self.library.youtube_import().map_err(|e| unsaved(&e))?;
        // Only playlists are left: that is what is gone on with.
        if last
            .as_ref()
            .is_some_and(|last| !last.finished && last.liked_done && last.list_done)
        {
            return self.drive(generation).await;
        }
        let kind = SourceKind::YouTube;
        let has_data = self.has_data(last.as_ref()).map_err(|e| unsaved(&e))?;
        if !has_data || last.as_ref().is_some_and(|last| !last.finished) {
            return Err(NO_IMPORT.to_owned());
        }
        let (signed_in, login) = self.account.ready_login().map_err(why)?;
        let recorded = last.is_some();
        let mut last = self.baseline(last, &login)?;
        let likes_run = self
            .library
            .likes_run(kind, last.run)
            .map_err(|e| unsaved(&e))?;
        let had = self
            .library
            .import_like_count(kind, likes_run)
            .map_err(|e| unsaved(&e))?;

        // With no record of the import, or with one given up before it read
        // any likes, only the songs can tell the account.
        let unverified = had > 0 && (!recorded || likes_run != last.run);
        let likes = self
            .new_likes(
                generation, signed_in, &login, &mut last, likes_run, unverified,
            )
            .await?;
        if unverified && !likes.met_known {
            return Err(OTHER_ACCOUNT.to_owned());
        }
        let (top, new) = likes.into_top();
        if !top.is_empty() {
            self.keep(generation, |library| {
                library.add_youtube_likes(&top, likes_run)
            })?;
        }
        self.lock().update.added(new);

        let listed = self.listed(generation, signed_in).await?;
        let sorted = self.keep(generation, |library| {
            sort_listed(library, SourceKind::YouTube, listed)
        })?;
        let (changed, refreshed) = self.lock().update.take(sorted);
        for id in refreshed {
            (self.wrote_playlist)(&id);
        }
        let import = self.keep(generation, |library| {
            library.queue_youtube_update(&changed, &last)
        })?;
        self.lock().update.queued = true;
        self.read_on(generation, signed_in, import, true).await
    }

    /// Reads the imported playlist again and adds the songs it has not seen: the
    /// likes and the list of playlists are not asked for.
    pub(super) async fn pull(
        &self,
        generation: u64,
        local: &str,
        playlist: &ImportedPlaylist,
    ) -> Result<(), String> {
        let last = self.library.youtube_import().map_err(|e| unsaved(&e))?;
        if last.as_ref().is_some_and(|last| !last.finished) {
            return Err(UNFINISHED_IMPORT.to_owned());
        }
        let (signed_in, login) = self.account.ready_login().map_err(why)?;
        let last = self.baseline(last, &login)?;
        let queued = YoutubePlaylist {
            youtube_id: playlist.remote_id.clone(),
            name: playlist.name.clone(),
            cover_url: playlist.cover_url.clone(),
            marker: playlist.marker.clone(),
        };
        self.lock().update.watch(&self.library, local);
        let import = self.keep(generation, |library| {
            library.queue_youtube_update(&[queued], &last)
        })?;
        self.lock().update.queued = true;
        self.read_on(generation, signed_in, import, false).await
    }

    /// The finished import an update or a pull goes on from: the last one, or,
    /// where none is recorded, one made up from the liked songs held.
    fn baseline(&self, last: Option<YoutubeImport>, login: &str) -> Result<YoutubeImport, String> {
        if let Some(last) = last {
            return Ok(last);
        }
        let run = self
            .library
            .latest_likes_run(SourceKind::YouTube)
            .map_err(|e| unsaved(&e))?;
        Ok(YoutubeImport {
            run: run.unwrap_or(1),
            login: login.to_owned(),
            owner: None,
            next_page: None,
            pages: 0,
            failures: 0,
            failed_page: None,
            read: 0,
            liked_done: true,
            list_done: true,
            found: 0,
            finished: true,
        })
    }

    /// Whether there is anything of an import to bring up to date.
    fn has_data(&self, last: Option<&YoutubeImport>) -> Result<bool, LibraryError> {
        Ok(last.is_some_and(|last| last.liked_done)
            || self.library.youtube_count()? > 0
            || self.library.has_imported_playlists(SourceKind::YouTube)?)
    }

    /// The liked songs down to the ones the import of `run` listed. Puts the sign-in and account of
    /// the first page on `last`, if it is the account of that import.
    async fn new_likes(
        &self,
        generation: u64,
        signed_in: Generation,
        login: &str,
        last: &mut YoutubeImport,
        run: u32,
        unverified: bool,
    ) -> Result<NewLikes<YoutubeEntry>, String> {
        let mut likes = NewLikes::start();
        let mut from: Option<Continuation> = None;
        for page in 0.. {
            let want = Want::Songs {
                list: LIKED.to_owned(),
                from: from.clone(),
            };
            let Got::Songs(songs) = self.ask(generation, signed_in, &want, page > 0).await? else {
                return Err(why(ServiceError::Unexpected));
            };
            if page == 0 {
                let same = match (&last.owner, &songs.owner) {
                    (Some(before), Some(now)) => before == now,
                    _ => last.login == login,
                };
                if !same {
                    return Err(OTHER_ACCOUNT.to_owned());
                }
                last.login = login.to_owned();
                last.owner = last.owner.take().or(songs.owner);
            }
            let ends = songs.next.is_none();
            let entries = self.judged(songs.entries, run).map_err(|e| unsaved(&e))?;
            if likes.page(entries, ends) {
                break;
            }
            if unverified && !likes.met_known && page + 1 >= ACCOUNT_PAGES {
                return Err(OTHER_ACCOUNT.to_owned());
            }
            // A list that does not move on, or has no end.
            if songs.next == from || page + 1 >= MAX_PAGES {
                return Err(why(ServiceError::Unexpected));
            }
            from = songs.next;
        }
        Ok(likes)
    }

    /// Each entry that would be kept, with its video and whether the import of
    /// `run` listed it.
    fn judged(
        &self,
        entries: Vec<YoutubeEntry>,
        run: u32,
    ) -> Result<Vec<(String, YoutubeEntry, bool)>, LibraryError> {
        let library: &Library = &self.library;
        let mut judged = Vec::with_capacity(entries.len());
        for entry in entries {
            let video = match &entry {
                YoutubeEntry::Song(track) => track.sources.first().map(|source| source.id.clone()),
                // One gone is kept only if the library knows it.
                YoutubeEntry::Unavailable(video) => library
                    .has_source(SourceKind::YouTube, video)?
                    .then(|| video.clone()),
            };
            if let Some(video) = video {
                let known = library.liked_by_import(SourceKind::YouTube, &video, run)?;
                judged.push((video, entry, known));
            }
        }
        Ok(judged)
    }

    /// Every playlist of the library's list.
    async fn listed(
        &self,
        generation: u64,
        signed_in: Generation,
    ) -> Result<Vec<YoutubePlaylist>, String> {
        let mut listed = Vec::new();
        let mut from: Option<Continuation> = None;
        for page in 0.. {
            let want = Want::Playlists { from: from.clone() };
            let Got::Playlists(found) = self.ask(generation, signed_in, &want, true).await? else {
                return Err(why(ServiceError::Unexpected));
            };
            listed.extend(found.playlists);
            if found.next.is_none() {
                break;
            }
            if found.next == from || page + 1 >= MAX_PAGES {
                return Err(why(ServiceError::Unexpected));
            }
            from = found.next;
        }
        Ok(listed)
    }

    /// One page of the liked songs or the list, after the pause between pages
    /// with `rest`.
    async fn ask(
        &self,
        generation: u64,
        signed_in: Generation,
        want: &Want,
        rest: bool,
    ) -> Result<Got, String> {
        if rest {
            self.account.gate().rest(PAGE_PAUSE, PAGE_SPREAD).await;
        }
        let wanted = || self.lock().generation == generation;
        self.account
            .import_page(signed_in, want, wanted)
            .await
            .map_err(why)?
            .ok_or_else(|| why(ServiceError::Unexpected))
    }
}
