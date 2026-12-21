use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use tokio::sync::watch;

use super::super::session::Profile;
use super::scrape::{self, Found};
use super::turn::{Turn, Turns};
use super::web;
use super::{
    Announce, Failure, Inner, LoginAttempt, MAX_BROKEN_BUNDLES, MAX_REDIRECTS, Method, Page,
    Public, Run, Status,
};
use crate::library::Library;
use crate::secrets::{ChunkedSecret, SecretError, SecretStore};
use crate::sources::soundcloud::Session;
use crate::sources::youtube::{
    AccountStatus, Gate, GateClock, GateError, GateView, ServiceError, Transport,
};

pub struct SoundCloud<S, T, C> {
    pub(super) secrets: ChunkedSecret<S>,
    pub(super) transport: T,
    pub(super) clock: C,
    pub(super) gate: Gate<C>,
    /// Held for a whole check, so there is one request sequence.
    pub(super) turn: Turns,
    /// The service itself, for work that must outlive whoever asked for it.
    pub(super) me: Weak<Self>,
    pub(super) inner: Mutex<Inner>,
    pub(super) announce: Announce,
    /// Rises with every change, for whoever waits on one.
    pub(super) changes: watch::Sender<u64>,
    /// Where radio answers are kept, once the library is open.
    pub(super) radios: OnceLock<Arc<Library>>,
    /// Held while a radio is written or all are dropped.
    pub(super) radio_writes: Mutex<()>,
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// Sends nothing.
    pub fn new(
        secrets: S,
        transport: T,
        clock: C,
        gate_state: PathBuf,
        announce: impl Fn(Status) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            secrets: ChunkedSecret::new(secrets),
            transport,
            gate: Gate::new(clock.clone(), gate_state),
            clock,
            turn: Default::default(),
            inner: Default::default(),
            announce: Box::new(announce),
            changes: watch::Sender::new(0),
            radios: OnceLock::new(),
            radio_writes: Mutex::default(),
        })
    }

    /// Told of every change, as when a cool-down ends.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Names the sign-in: it differs after a login or a disconnect.
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    pub fn status(&self) -> Status {
        self.snapshot(&self.lock())
    }

    /// Starts a login. An earlier one still open can no longer finish.
    pub fn begin_login(&self) -> LoginAttempt {
        let mut inner = self.lock();
        inner.attempts += 1;
        let attempt = LoginAttempt(inner.attempts);
        inner.pending = Some(attempt);
        attempt
    }

    /// Stores the captured session. False when the attempt is no longer the
    /// current one.
    pub fn complete_login(
        &self,
        attempt: LoginAttempt,
        session: &Session,
    ) -> Result<bool, SecretError> {
        let mut inner = self.lock();
        if inner.pending != Some(attempt) {
            return Ok(false);
        }
        // The id is public and belongs to the web player, not to a login.
        let client_id = self.stored().ok().flatten().and_then(|old| old.client_id);
        self.save(&Session {
            client_id,
            ..session.clone()
        })?;
        self.replaced(&mut inner);
        drop(inner);
        self.forget_radios();
        Ok(true)
    }

    /// Says why the login of `attempt` gave no session, if it is still the
    /// current one, and tells whether it was.
    pub fn fail_login(&self, attempt: LoginAttempt, message: &str) -> bool {
        let mut inner = self.lock();
        let current = inner.pending == Some(attempt);
        if current {
            inner.problem = Some(message.to_owned());
            self.changed(&mut inner);
        }
        current
    }

    /// Forgets the session and cancels a login or a check in progress. A
    /// cool-down or pause stays.
    pub fn disconnect(&self) -> Result<(), SecretError> {
        let mut inner = self.lock();
        let cleared = self.secrets.clear();
        self.replaced(&mut inner);
        drop(inner);
        self.forget_radios();
        cleared
    }

    /// Ends a pause. Sends nothing and keeps a running cool-down.
    pub fn resume(&self) {
        let mut inner = self.lock();
        self.gate.resume();
        self.changed(&mut inner);
    }

    /// Asks SoundCloud who is signed in, which also proves that the session
    /// works. Sends nothing without a usable session.
    pub async fn check(&self) {
        let mut turn = self.turn.take().await;
        let generation = {
            let mut inner = self.lock();
            match self.usable(&inner) {
                Ok(Some(_)) => {}
                Ok(None) => return,
                Err(_) => {
                    inner.problem = Failure::Unreadable.problem();
                    self.changed(&mut inner);
                    return;
                }
            }
            inner.checking = true;
            inner.problem = None;
            self.changed(&mut inner);
            inner.generation
        };
        let run = Run {
            generation,
            wanted: &|| true,
            song: false,
            several: false,
            link: None,
        };
        let outcome = self.verify(&mut turn, run).await;
        let mut inner = self.lock();
        // A login or a disconnect has said how things stand since.
        if inner.generation != generation {
            return;
        }
        inner.checking = false;
        inner.problem = outcome.err().and_then(Failure::problem);
        self.changed(&mut inner);
    }

    /// Waits for a cool-down to end, if one is running, and says so. Sends
    /// nothing.
    pub async fn watch_cooldown(&self) {
        let mut waited = false;
        while let GateView::CoolingDown { until_ms } = self.gate.view() {
            self.gate.nap_until(until_ms).await;
            waited = true;
        }
        if waited {
            self.changed(&mut self.lock());
        }
    }

    /// Whether a song may be asked for before its turn: signed in, and the gate
    /// open. The stored session is read only after a change, so this is cheap to
    /// ask often.
    pub fn open(&self) -> bool {
        let mut inner = self.lock();
        let signed_in = match inner.signed_in {
            Some(known) => known,
            None => match self.usable(&inner) {
                Ok(session) => *inner.signed_in.insert(session.is_some()),
                // Not remembered: the next read may work.
                Err(_) => false,
            },
        };
        signed_in && self.gate.view() == GateView::Ready
    }

    /// Announces the end of every cool-down, also one that a song's requests
    /// ran into, for as long as the service lives. Sends nothing.
    pub async fn follow_cooldowns(&self) {
        let mut changes = self.watch();
        loop {
            changes.borrow_and_update();
            if matches!(self.gate.view(), GateView::CoolingDown { .. }) {
                self.watch_cooldown().await;
            } else if changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// The session, if a search may be sent now.
    pub(super) fn ready(&self, inner: &mut Inner) -> Result<(), ServiceError> {
        let refused = match self.stored().map_err(|_| ServiceError::Unreadable)? {
            None => ServiceError::Disconnected,
            Some(session) if session.expired || inner.rejected => ServiceError::Expired,
            Some(_) => {
                return match self.gate.view() {
                    GateView::Ready => Ok(()),
                    GateView::CoolingDown { .. } => Err(GateError::CoolingDown.into()),
                    GateView::Paused { .. } => Err(GateError::Paused.into()),
                };
            }
        };
        inner.searches.clear();
        Err(refused)
    }

    /// The stored session, if it is still the one of `generation`.
    pub(super) fn session_of(&self, generation: u64) -> Result<Session, Failure> {
        let inner = self.lock();
        if inner.generation != generation {
            return Err(Failure::Superseded);
        }
        let usable = self.usable(&inner).map_err(|_| Failure::Unreadable)?;
        usable.ok_or(Failure::Superseded)
    }

    pub(super) async fn verify(&self, turn: &mut Turn, run: Run<'_>) -> Result<(), Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        let profile = self
            .signed(turn, run, &mut session, &web::me, &web::parse_me)
            .await?;
        self.keep_profile(run.generation, profile)
    }

    pub(super) fn keep_profile(&self, generation: u64, profile: Profile) -> Result<(), Failure> {
        self.update(generation, |session| session.profile = Some(profile))
    }

    /// Looks the web player's id up and keeps it.
    pub(super) async fn renew_client_id(
        &self,
        run: Run<'_>,
        session: &mut Session,
    ) -> Result<(), Failure> {
        let found = self.scrape(run, session).await;
        let found = found.map_err(|failure| match failure {
            Failure::Unexpected => Failure::PlayerUnexpected,
            other => other,
        })?;
        if session.client_id.as_ref() != Some(&found) {
            self.update(run.generation, |stored| {
                stored.client_id = Some(found.clone())
            })?;
            session.client_id = Some(found);
        }
        Ok(())
    }

    /// Reads the home page, then its bundles from last to first until one holds
    /// an id: it usually sits in one of the last.
    pub(super) async fn scrape(&self, run: Run<'_>, session: &Session) -> Result<String, Failure> {
        let home = self
            .page(run, session, web::HOME_URL, Public::Home)
            .await?
            .ok_or(Failure::Unexpected)?;
        // A query string match can be another service's id.
        let mut fallback = None;
        let mut broken = 0;
        let bundles = scrape::bundle_urls(&home);
        for url in bundles.iter().rev().take(scrape::MAX_BUNDLES) {
            let page = self.page(run, session, url.as_str(), Public::Bundle);
            let Some(script) = page.await? else {
                broken += 1;
                if broken == MAX_BROKEN_BUNDLES {
                    return Err(Failure::Unexpected);
                }
                continue;
            };
            broken = 0;
            match scrape::client_id(&script) {
                Some(Found::Key(id)) => return Ok(id),
                Some(Found::Query(id)) => {
                    fallback.get_or_insert(id);
                }
                None => {}
            }
        }
        fallback.ok_or(Failure::NoClientId)
    }

    /// One public page, following its redirects. `None` for a broken bundle.
    pub(super) async fn page(
        &self,
        run: Run<'_>,
        session: &Session,
        url: &str,
        kind: Public,
    ) -> Result<Option<String>, Failure> {
        let mut url = url.to_owned();
        for _ in 0..=MAX_REDIRECTS {
            let request = web::page(session, &url);
            let judge = |reply| kind.judge(&url, reply);
            match self.send(run, Method::Get, request, judge).await? {
                Page::Body(body) => return Ok(Some(body)),
                Page::Broken => return Ok(None),
                Page::Redirect(target) => url = target,
            }
        }
        Err(Failure::Unexpected)
    }

    /// Changes the stored session, if it is still the one of `generation`.
    pub(super) fn update(
        &self,
        generation: u64,
        change: impl FnOnce(&mut Session),
    ) -> Result<(), Failure> {
        let inner = self.lock();
        if inner.generation != generation {
            return Err(Failure::Superseded);
        }
        let usable = self.usable(&inner).map_err(|_| Failure::Unreadable)?;
        let mut session = usable.ok_or(Failure::Superseded)?;
        change(&mut session);
        self.save(&session).map_err(|_| Failure::Unsaved)
    }

    /// A login or a disconnect: what ran for the earlier session is stale.
    pub(super) fn replaced(&self, inner: &mut Inner) {
        inner.generation += 1;
        inner.pending = None;
        inner.rejected = false;
        inner.checking = false;
        inner.problem = None;
        self.changed(inner);
    }

    /// Announces how things stand. Called under the lock, so announcements
    /// arrive in the order the changes happened.
    pub(super) fn changed(&self, inner: &mut Inner) {
        inner.revision += 1;
        let status = self.snapshot(inner);
        if self.stored().is_ok() {
            inner.signed_in = Some(status.account == AccountStatus::Connected);
        }
        (self.announce)(status);
        self.changes.send_replace(inner.revision);
    }

    pub(super) fn snapshot(&self, inner: &Inner) -> Status {
        let stored = self.stored();
        let account = match &stored {
            Ok(Some(session)) if session.expired || inner.rejected => AccountStatus::Expired,
            Ok(Some(_)) => AccountStatus::Connected,
            Ok(None) => AccountStatus::Disconnected,
            // Credential Manager did not answer: what was known last stands.
            Err(_) if inner.rejected => AccountStatus::Expired,
            Err(_) if inner.signed_in == Some(true) => AccountStatus::Connected,
            Err(_) => AccountStatus::Disconnected,
        };
        let name = stored
            .ok()
            .flatten()
            .filter(|_| account == AccountStatus::Connected)
            .and_then(|session| session.profile)
            .map(|profile| profile.name);
        Status {
            revision: inner.revision,
            account,
            name,
            checking: inner.checking,
            problem: inner.problem.clone(),
            gate: self.gate.view(),
        }
    }

    /// The stored session, if there is one. Only `Ok(None)` means signed out:
    /// an error says nothing about whether there is one.
    pub(super) fn stored(&self) -> Result<Option<Session>, SecretError> {
        let Some(bytes) = self.secrets.load()? else {
            return Ok(None);
        };
        Ok(serde_json::from_slice(&bytes).ok())
    }

    /// The stored session, if it may be sent.
    pub(super) fn usable(&self, inner: &Inner) -> Result<Option<Session>, SecretError> {
        let stored = self.stored()?;
        Ok(stored.filter(|session| !session.expired && !inner.rejected))
    }

    pub(super) fn save(&self, session: &Session) -> Result<(), SecretError> {
        // The error is dropped: it could quote the content.
        let bytes = serde_json::to_vec(session).map_err(|_| SecretError::Store)?;
        self.secrets.save(&bytes)
    }

    /// A panic elsewhere must not lock the account for good.
    pub(super) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
