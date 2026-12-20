//! A song's radio: the answer the library keeps, or one request through the
//! gate for the first page of its related songs.

use super::*;
use crate::catalog::{SourceKind, Track};

fn related(body: &str) -> Option<Vec<Track>> {
    search::related(body, web::SEARCH_PAGE)
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// Keeps radio answers in `library`. Without one, every radio is asked for.
    pub fn keep_radios_in(&self, library: Arc<Library>) {
        // Set once, at start.
        let _ = self.radios.set(library);
    }

    /// The songs related to the song `id` that can be played, without that
    /// song. A kept answer sends nothing; otherwise one request, none if
    /// `wanted` says no once it is this radio's turn. An `id` that is not a
    /// number is no song SoundCloud has.
    pub async fn radio(
        &self,
        id: &str,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Vec<Track>, ServiceError> {
        let number = Some(id)
            .filter(|id| id.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|id| id.parse::<u64>().ok());
        let Some(number) = number else {
            return Ok(Vec::new());
        };
        let (generation, login) = self.radio_login()?;
        if let Some(songs) = self.kept_radio_off_thread(&login, id).await {
            return Ok(songs);
        }
        // A blocked gate answers at once, without waiting behind an import.
        self.ready(&mut self.lock())?;
        let mut turn = self.turn.take().await;
        if !wanted() {
            return Err(GateError::Superseded.into());
        }
        // The same seed may have been answered while this one waited.
        if let Some(songs) = self.kept_radio_off_thread(&login, id).await {
            return Ok(songs);
        }
        self.ready(&mut self.lock())?;
        let run = Run {
            generation,
            wanted: &wanted,
            song: true,
            several: false,
            link: None,
        };
        let outcome = self.ask_related(&mut turn, run, number).await;
        // An answer that was paid for is kept, wanted or not.
        if let Ok(songs) = &outcome
            && let Some(service) = self.me.upgrade()
        {
            let (login, id, songs) = (login.clone(), id.to_owned(), songs.clone());
            let kept = tokio::task::spawn_blocking(move || {
                service.keep_radio(generation, &login, &id, &songs);
            });
            // A write that panicked kept nothing: the radio is asked for again.
            let _ = kept.await;
        }
        // The requests may have changed the gate or ended the session.
        self.changed(&mut self.lock());
        Ok(outcome?)
    }

    /// [`Self::kept_radio`], off the async workers: the library may be busy.
    async fn kept_radio_off_thread(&self, login: &str, id: &str) -> Option<Vec<Track>> {
        let service = self.me.upgrade()?;
        let (login, id) = (login.to_owned(), id.to_owned());
        let read = tokio::task::spawn_blocking(move || service.kept_radio(&login, &id));
        read.await.ok().flatten()
    }

    async fn ask_related(
        &self,
        turn: &mut Turn,
        run: Run<'_>,
        id: u64,
    ) -> Result<Vec<Track>, Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        let request = |session: &Session, client_id: &str| web::related(session, client_id, id);
        match self
            .signed(turn, run, &mut session, &request, &related)
            .await
        {
            Ok(mut songs) => {
                let seed = id.to_string();
                songs.retain(|song| song.sources.iter().all(|source| source.id != seed));
                Ok(songs)
            }
            // A song that is gone has nothing related to it.
            Err(Failure::Gone) => Ok(Vec::new()),
            Err(failure) => Err(failure),
        }
    }

    /// The radio of `id` kept for the login there is, which sends nothing.
    pub(in crate::sources::soundcloud) fn kept(&self, id: &str) -> Option<Vec<Track>> {
        let (_, login) = self.radio_login().ok()?;
        self.kept_radio(&login, id)
    }

    /// The name of the login whose kept radios may be shown, if one is signed
    /// in. Sends nothing and does not ask the gate.
    pub fn shown_login(&self) -> Option<String> {
        self.radio_login().ok().map(|(_, login)| login)
    }

    /// The login a radio may be had for, kept or asked for.
    fn radio_login(&self) -> Result<(u64, String), ServiceError> {
        let inner = self.lock();
        match self.stored().map_err(|_| ServiceError::Unreadable)? {
            None => Err(ServiceError::Disconnected),
            Some(session) if session.expired || inner.rejected => Err(ServiceError::Expired),
            Some(session) => Ok((inner.generation, session.login_id())),
        }
    }

    /// Drops every kept radio, as the login they belong to is gone. Not to be
    /// called under the account's lock.
    pub(super) fn forget_radios(&self) {
        let _writing = self
            .radio_writes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(library) = self.radios.get() {
            // A row that stays is of a login that is never asked about again.
            let _ = library.forget_radios(SourceKind::SoundCloud);
        }
    }

    /// A library that fails keeps nothing: the radio is asked for.
    fn kept_radio(&self, login: &str, id: &str) -> Option<Vec<Track>> {
        let library = self.radios.get()?;
        let kept = library.radio(SourceKind::SoundCloud, login, id);
        kept.ok().flatten()
    }

    fn keep_radio(&self, generation: u64, login: &str, id: &str, songs: &[Track]) {
        // Held, so a disconnect cannot drop the rows between check and write.
        let _writing = self
            .radio_writes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if generation != self.generation() {
            return;
        }
        if let Some(library) = self.radios.get() {
            let _ = library.keep_radio(SourceKind::SoundCloud, login, id, songs);
        }
    }
}

#[cfg(test)]
mod tests;
