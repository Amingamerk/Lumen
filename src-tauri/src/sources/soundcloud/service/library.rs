//! What an import asks of the account: one reply at a time, each in its own turn,
//! so that a search or a song can go in between.

use super::super::pages::{self, AskedSongs, Contents, LikesPage, ListPage};
use super::super::{Session, web};
use super::{Failure, Run, SoundCloud, StreamFault, Turn};
use crate::secrets::SecretStore;
use crate::sources::youtube::{GateClock, Transport};

/// One reply an import wants.
#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    Likes {
        user: u64,
        next: Option<String>,
    },
    Playlists {
        user: u64,
        next: Option<String>,
    },
    Playlist(u64),
    /// Songs by id: digits only.
    Songs(Vec<String>),
}

#[derive(Debug)]
pub enum Got {
    Likes(LikesPage),
    Playlists(ListPage),
    Playlist(Contents),
    Songs(AskedSongs),
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// The sign-in an import runs for and whose account it is, asking SoundCloud
    /// if that is not known yet.
    pub async fn account(
        &self,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<(u64, u64), StreamFault> {
        let generation = self.ready_login()?;
        let mut turn = self.turn.take().await;
        let run = Run {
            generation,
            wanted: &wanted,
            song: false,
            several: false,
            link: None,
        };
        let mut profile = self.session_of(generation)?.profile;
        if profile.is_none() {
            let outcome = self.verify(&mut turn, run).await;
            self.changed(&mut self.lock());
            outcome?;
            profile = self.session_of(generation)?.profile;
        }
        let user = profile.ok_or(StreamFault::Unexpected)?.id;
        Ok((generation, user))
    }

    /// The wanted reply, for the sign-in of `generation`. Sends nothing once
    /// `wanted` says no. [`StreamFault::Barred`] means that a playlist is not
    /// there, [`StreamFault::NoSongs`] that several songs got an empty reply.
    pub async fn read(
        &self,
        generation: u64,
        want: &Want,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Got, StreamFault> {
        if self.ready_login()? != generation {
            return Err(StreamFault::Superseded);
        }
        let mut turn = self.turn.take().await;
        if !wanted() {
            return Err(StreamFault::Superseded);
        }
        let run = Run {
            generation,
            wanted: &wanted,
            song: matches!(want, Want::Playlist(_)),
            several: matches!(want, Want::Songs(songs) if songs.len() > 1),
            link: None,
        };
        let outcome = self.reply_to(&mut turn, run, want).await;
        // The requests may have changed the gate or ended the session.
        self.changed(&mut self.lock());
        Ok(outcome?)
    }

    async fn reply_to(&self, turn: &mut Turn, run: Run<'_>, want: &Want) -> Result<Got, Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        match want {
            Want::Likes { user, next } => {
                let path = web::likes_path(*user);
                let request = |session: &Session, id: &str| {
                    web::list_page(session, id, &path, next.as_deref())
                };
                let parse = |body: &str| pages::likes(body, *user).map(Got::Likes);
                self.signed(turn, run, &mut session, &request, &parse).await
            }
            Want::Playlists { user, next } => {
                let path = web::playlists_path(*user);
                let request = |session: &Session, id: &str| {
                    web::list_page(session, id, &path, next.as_deref())
                };
                let parse = |body: &str| pages::playlists(body, *user).map(Got::Playlists);
                self.signed(turn, run, &mut session, &request, &parse).await
            }
            Want::Playlist(playlist) => {
                let request = |session: &Session, id: &str| web::playlist(session, id, *playlist);
                let parse = |body: &str| pages::contents(body, *playlist).map(Got::Playlist);
                self.signed(turn, run, &mut session, &request, &parse).await
            }
            Want::Songs(songs) => {
                let request = |session: &Session, id: &str| web::tracks(session, id, songs);
                let parse = |body: &str| pages::songs(body, songs).map(Got::Songs);
                self.signed(turn, run, &mut session, &request, &parse).await
            }
        }
    }
}
