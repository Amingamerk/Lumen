use super::*;

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// One request as the signed-in user. A 401 or 403 looks the id up again and
    /// asks once more; a second refusal expires the session.
    pub(super) async fn signed<R, F, P>(
        &self,
        run: Run<'_>,
        session: &mut Session,
        request: &F,
        parse: &P,
    ) -> Result<R, Failure>
    where
        F: Fn(&Session, &str) -> Request + Sync,
        P: Fn(&str) -> Option<R> + Sync,
    {
        match self.ask(run, session, request, parse).await {
            Err(Failure::Refused) => {}
            other => return other,
        }
        let jitter = random_wait(self.clock.jitter(), 1_000);
        self.clock.sleep(RETRY_PAUSE + jitter).await;
        self.renew_client_id(run, session).await?;
        let again = self.ask(run, session, request, parse).await;
        if matches!(again, Err(Failure::Refused)) {
            self.expire(run.generation);
        }
        again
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
        self.send(run, request(session, client_id), judge).await
    }

    /// Sends one request through the gate. A bot check and a 429 are read here;
    /// `judge` reads every other reply.
    pub(super) async fn send<R>(
        &self,
        run: Run<'_>,
        request: Request,
        judge: impl FnOnce(Response) -> (Verdict, Result<R, Failure>),
    ) -> Result<R, Failure> {
        let current = || {
            // The lock is given up before the caller is asked.
            let same = self.lock().generation == run.generation;
            same && (run.wanted)()
        };
        let work = || async {
            let jitter = random_wait(self.clock.jitter(), JITTER_MS);
            if !jitter.is_zero() {
                self.clock.sleep(jitter).await;
            }
            if !current() {
                return (Verdict::Neutral, Err(Failure::Superseded));
            }
            match self.transport.get(request).await {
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
        match self.gate.run(Kind::Api, current, work).await {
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
        if let Some(session) = self.stored()
            && self.save(&session.into_expired()).is_err()
        {
            self.gate.pause(PauseReason::ExpiryUnsaved);
        }
    }
}
