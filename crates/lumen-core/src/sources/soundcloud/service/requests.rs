use super::*;

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// One request as the signed-in user. A token that runs out is replaced
    /// first. A 401 or 403 replaces the token, unless that was just done, then
    /// looks the id up again; a refusal after all that expires the session.
    ///
    /// Takes the turn: a refresh token works once, so two of these must not
    /// overlap.
    pub(super) async fn signed<R, F, P>(
        &self,
        turn: &mut Turn,
        run: Run<'_>,
        session: &mut Session,
        request: &F,
        parse: &P,
    ) -> Result<R, Failure>
    where
        F: Fn(&Session, &str) -> Request + Sync,
        P: Fn(&str) -> Option<R> + Sync,
    {
        let mut refreshed = false;
        if session.needs_refresh(self.clock.wall_ms() / 1_000) {
            self.refresh_oauth_token(turn, run, session).await?;
            refreshed = true;
        }
        match self.ask(run, session, request, parse).await {
            Err(Failure::Refused) => {}
            other => return other,
        }
        let jitter = random_wait(self.clock.jitter(), 1_000);
        self.clock.sleep(RETRY_PAUSE + jitter).await;
        if !refreshed && session.refresh_token.is_some() {
            self.refresh_oauth_token(turn, run, session).await?;
            match self.ask(run, session, request, parse).await {
                Err(Failure::Refused) => {}
                other => return other,
            }
        }
        self.renew_client_id(run, session).await?;
        let again = self.ask(run, session, request, parse).await;
        if matches!(again, Err(Failure::Refused)) {
            self.expire(run.generation);
        }
        again
    }

    /// Trades the refresh token for new tokens, and saves them before they are
    /// used. Only a refusal expires the session: after anything else the same
    /// refresh token is tried again later.
    ///
    /// The request and the save run as one task that owns the turn. Dropping
    /// the caller, as a skipped song does, only drops the wait: the service may
    /// already have replaced the token, and the new one must not be lost.
    async fn refresh_oauth_token(
        &self,
        turn: &mut Turn,
        run: Run<'_>,
        session: &mut Session,
    ) -> Result<(), Failure> {
        if !(run.wanted)() {
            return Err(Failure::Superseded);
        }
        let service = self.me.upgrade().ok_or(Failure::Superseded)?;
        let guard = turn.lend().ok_or(Failure::Superseded)?;
        let generation = run.generation;
        let before = session.clone();
        let task = tokio::spawn(async move {
            let outcome = service.spend_refresh_token(generation, before).await;
            if matches!(outcome, Err(Failure::Refused)) {
                // Nobody may be left to say that the session has ended.
                service.changed(&mut service.lock());
            }
            (outcome, guard)
        });
        // An error is a panic in the task, which has let go of the turn.
        let (outcome, guard) = task.await.map_err(|_| Failure::Unexpected)?;
        turn.give_back(guard);
        *session = outcome?;
        Ok(())
    }

    /// Sends the refresh token and saves what comes back. Returns `session`
    /// with the new tokens.
    async fn spend_refresh_token(
        &self,
        generation: u64,
        mut session: Session,
    ) -> Result<Session, Failure> {
        let run = Run {
            generation,
            wanted: &|| true,
            song: false,
            several: false,
            link: None,
        };
        let refresh_token = session.refresh_token.as_deref().ok_or(Failure::Refused)?;
        let claims = session.jwt_claims();
        let client_id = claims
            .client_id
            .as_deref()
            .or(session.client_id.as_deref())
            .ok_or(Failure::NoClientId)?;
        let request = web::refresh(&session, client_id, refresh_token);
        let judge = |reply: Response| match reply.status {
            // Neutral: only an answer from the web API is progress.
            200 => match web::parse_refresh(&reply.body) {
                Some(tokens) => (Verdict::Neutral, Ok(tokens)),
                None if web::names_a_captcha(&reply.body) => {
                    (Verdict::BotCheck, Err(Failure::BotCheck))
                }
                None => (Verdict::Failure, Err(Failure::Unexpected)),
            },
            400 | 401 | 403 if web::names_a_captcha(&reply.body) => {
                (Verdict::BotCheck, Err(Failure::BotCheck))
            }
            400 | 401 | 403 => (Verdict::Rejected, Err(Failure::Refused)),
            _ => (Verdict::Failure, Err(Failure::Unexpected)),
        };
        let refreshed = match self.send(run, Method::Post, request, judge).await {
            Ok(tokens) => tokens,
            Err(failure) => {
                if failure == Failure::Refused {
                    self.expire(run.generation);
                }
                return Err(failure);
            }
        };
        let new_access = refreshed.access_token;
        let new_refresh = refreshed
            .refresh_token
            .or_else(|| session.refresh_token.clone());
        // Saved even if nobody wants the answer any more: the old refresh token
        // is spent.
        self.update(run.generation, |stored| {
            stored.pin_login_id();
            stored.oauth_token = new_access.clone();
            stored.refresh_token = new_refresh.clone();
        })?;
        session.pin_login_id();
        session.oauth_token = new_access;
        session.refresh_token = new_refresh;
        Ok(session)
    }

    pub(super) async fn ask<R, F, P>(
        &self,
        run: Run<'_>,
        session: &Session,
        request: &F,
        parse: &P,
    ) -> Result<R, Failure>
    where
        F: Fn(&Session, &str) -> Request + Sync,
        P: Fn(&str) -> Option<R> + Sync,
    {
        let client_id = session.client_id.as_deref().ok_or(Failure::NoClientId)?;
        let judge = |reply: Response| match reply.status {
            200 => match parse(&reply.body) {
                Some(parsed) => (Verdict::Success, Ok(parsed)),
                None if web::names_a_captcha(&reply.body) => {
                    (Verdict::BotCheck, Err(Failure::BotCheck))
                }
                // Neither progress nor a failure: what is asked next tells.
                None if run.several && pages::names_nothing(&reply.body) => {
                    (Verdict::Neutral, Err(Failure::NoSongs))
                }
                None => (Verdict::Failure, Err(Failure::Unexpected)),
            },
            401 | 403 => (Verdict::Rejected, Err(Failure::Refused)),
            // The song is the problem, not SoundCloud.
            404 if run.song => (Verdict::Neutral, Err(Failure::Gone)),
            _ => (Verdict::Failure, Err(Failure::Unexpected)),
        };
        self.send(run, Method::Get, request(session, client_id), judge)
            .await
    }

    /// Sends one request through the gate. A bot check and a 429 are read here;
    /// `judge` reads every other reply.
    pub(super) async fn send<R>(
        &self,
        run: Run<'_>,
        method: Method,
        request: Request,
        judge: impl FnOnce(Response) -> (Verdict, Result<R, Failure>),
    ) -> Result<R, Failure> {
        let current = || {
            // The lock is given up before the caller is asked.
            let same = self.lock().generation == run.generation;
            same && (run.wanted)()
        };
        let work = || async {
            // One that follows its lead goes at once: the lead has waited.
            let jitter = match run.link {
                Some(Link::Follows(_)) => Duration::ZERO,
                _ => random_wait(self.clock.jitter(), JITTER_MS),
            };
            if !jitter.is_zero() {
                self.clock.sleep(jitter).await;
            }
            if !current() {
                return (Verdict::Neutral, Err(Failure::Superseded));
            }
            let sent = match method {
                Method::Get => self.transport.get(request).await,
                Method::Post => self.transport.post(request).await,
            };
            match sent {
                // Nothing reached SoundCloud.
                Err(TransportError::Connect) => (Verdict::Neutral, Err(Failure::Offline)),
                Err(TransportError::Timeout | TransportError::Other) => {
                    (Verdict::Failure, Err(Failure::Offline))
                }
                Ok(reply) if web::is_bot_check(&reply) => {
                    (Verdict::BotCheck, Err(Failure::BotCheck))
                }
                Ok(reply) if reply.status == 429 => {
                    let retry_after = reply.retry_after;
                    let verdict = Verdict::RateLimited { retry_after };
                    (verdict, Err(Failure::RateLimited))
                }
                Ok(reply) => judge(reply),
            }
        };
        match self
            .gate
            .run_linked(Kind::Api, run.link, current, work)
            .await
        {
            Ok(sent) => sent,
            Err(GateError::Superseded) => Err(Failure::Superseded),
            Err(refused) => Err(Failure::Gate(refused)),
        }
    }

    /// Marks the session as refused. It is not sent again, even if that cannot
    /// be saved.
    pub(super) fn expire(&self, generation: u64) {
        let mut inner = self.lock();
        if inner.generation != generation {
            return;
        }
        inner.rejected = true;
        let saved = match self.stored() {
            Ok(Some(session)) => self.save(&session.into_expired()),
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        if saved.is_err() {
            self.gate.pause(PauseReason::ExpiryUnsaved);
        }
    }
}
