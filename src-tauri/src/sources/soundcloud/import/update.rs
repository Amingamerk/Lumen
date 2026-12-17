//! The update of the last import: the likes from the newest until the known
//! ones, the list of playlists, and only the playlists that are new or were
//! changed since.

use super::{Import, MAX_PAGES, unsaved, why};
use crate::catalog::SourceKind;
use crate::library::{LibraryError, SoundcloudImport, SoundcloudPlaylist, SoundcloudSong};
use crate::secrets::SecretStore;
use crate::sources::import::{ACCOUNT_PAGES, NO_IMPORT, NewLikes, OTHER_ACCOUNT, sort_listed};
use crate::sources::soundcloud::StreamFault;
use crate::sources::soundcloud::service::{Got, Want};
use crate::sources::youtube::{GateClock, Transport};

impl<S, T, C> Import<S, T, C>
where
    S: SecretStore + Send + Sync,
    T: Transport,
    C: GateClock + Clone,
{
    /// Reads what is new since the last import. The error is the text to show.
    pub(super) async fn bring_up_to_date(&self, generation: u64) -> Result<(), String> {
        let last = self.library.soundcloud_import().map_err(|e| unsaved(&e))?;
        // Only playlists are left: that is what is gone on with.
        if last
            .as_ref()
            .is_some_and(|last| !last.finished && last.liked_done && last.list_done)
        {
            return self.drive(generation).await;
        }
        let kind = SourceKind::SoundCloud;
        let has_data = self.has_data(last.as_ref()).map_err(|e| unsaved(&e))?;
        if !has_data || last.as_ref().is_some_and(|last| !last.finished) {
            return Err(NO_IMPORT.to_owned());
        }
        let wanted = || self.lock().generation == generation;
        let (login, user) = self.account.account(wanted).await.map_err(why)?;
        let recorded = last.is_some();
        let last = match last {
            Some(last) => last,
            None => SoundcloudImport {
                run: self
                    .library
                    .latest_likes_run(kind)
                    .map_err(|e| unsaved(&e))?
                    .unwrap_or(1),
                user_id: user,
                next_page: None,
                pages: 0,
                read: 0,
                liked_done: true,
                list_done: true,
                found: 0,
                finished: true,
            },
        };
        if user != last.user_id {
            return Err(OTHER_ACCOUNT.to_owned());
        }
        let likes_run = self
            .library
            .likes_run(kind, last.run)
            .map_err(|e| unsaved(&e))?;
        let had = self
            .library
            .import_like_count(kind, likes_run)
            .map_err(|e| unsaved(&e))?;

        // With no record of the import, or with one given up before it read
        // any likes, which names whoever began it, only the songs can tell
        // the account.
        let unverified = had > 0 && (!recorded || likes_run != last.run);
        let likes = self
            .new_likes(generation, login, user, likes_run, unverified)
            .await?;
        if unverified && !likes.met_known {
            return Err(OTHER_ACCOUNT.to_owned());
        }
        let (top, new) = likes.into_top();
        if !top.is_empty() {
            self.keep(generation, |library| {
                library.add_soundcloud_likes(&top, likes_run)
            })?;
        }
        self.lock().update.added(new);

        let listed = self.listed(generation, login, user).await?;
        let sorted = self.keep(generation, |library| {
            sort_listed(library, SourceKind::SoundCloud, listed)
        })?;
        let (changed, refreshed) = self.lock().update.take(sorted);
        for id in refreshed {
            (self.wrote_playlist)(&id);
        }
        let import = self.keep(generation, |library| {
            library.queue_soundcloud_update(&changed, &last)
        })?;
        self.lock().update.queued = true;
        self.read_queue(generation, login, import).await
    }

    /// Whether there is anything of an import to bring up to date.
    fn has_data(&self, last: Option<&SoundcloudImport>) -> Result<bool, LibraryError> {
        Ok(last.is_some_and(|last| last.liked_done)
            || self.library.soundcloud_count()? > 0
            || self
                .library
                .has_imported_playlists(SourceKind::SoundCloud)?)
    }

    /// The likes down to those the import of `run` listed.
    async fn new_likes(
        &self,
        generation: u64,
        login: u64,
        user: u64,
        run: u32,
        unverified: bool,
    ) -> Result<NewLikes<SoundcloudSong>, String> {
        let mut likes = NewLikes::start();
        let mut next: Option<String> = None;
        for page in 0.. {
            let want = Want::Likes {
                user,
                next: next.clone(),
            };
            let Got::Likes(found) = self.ask(generation, login, &want).await? else {
                return Err(why(StreamFault::Unexpected));
            };
            let ends = found.next.is_none();
            let mut songs = Vec::with_capacity(found.songs.len());
            for song in found.songs {
                let Some(source) = song.track.sources.first() else {
                    continue;
                };
                let id = source.id.clone();
                let known = self
                    .library
                    .liked_by_import(SourceKind::SoundCloud, &id, run)
                    .map_err(|e| unsaved(&e))?;
                songs.push((id, song, known));
            }
            if likes.page(songs, ends) {
                break;
            }
            if unverified && !likes.met_known && page + 1 >= ACCOUNT_PAGES {
                return Err(OTHER_ACCOUNT.to_owned());
            }
            // A list that does not move on, or has no end.
            if found.next == next || page + 1 >= MAX_PAGES {
                return Err(why(StreamFault::Unexpected));
            }
            next = found.next;
        }
        Ok(likes)
    }

    /// Every playlist of the account's list.
    async fn listed(
        &self,
        generation: u64,
        login: u64,
        user: u64,
    ) -> Result<Vec<SoundcloudPlaylist>, String> {
        let mut listed = Vec::new();
        let mut next: Option<String> = None;
        for page in 0.. {
            let want = Want::Playlists {
                user,
                next: next.clone(),
            };
            let Got::Playlists(found) = self.ask(generation, login, &want).await? else {
                return Err(why(StreamFault::Unexpected));
            };
            listed.extend(found.playlists);
            if found.next.is_none() {
                break;
            }
            if found.next == next || page + 1 >= MAX_PAGES {
                return Err(why(StreamFault::Unexpected));
            }
            next = found.next;
        }
        Ok(listed)
    }

    async fn ask(&self, generation: u64, login: u64, want: &Want) -> Result<Got, String> {
        let wanted = || self.lock().generation == generation;
        self.account.read(login, want, wanted).await.map_err(why)
    }
}
