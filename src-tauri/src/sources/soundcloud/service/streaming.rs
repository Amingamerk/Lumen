use super::*;

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// The login a stream may be asked for with now. Sends nothing.
    pub fn ready_login(&self) -> Result<u64, StreamFault> {
        let inner = self.lock();
        match self.stored().map_err(|_| StreamFault::Unreadable)? {
            None => Err(StreamFault::Disconnected),
            Some(session) if session.expired || inner.rejected => Err(StreamFault::Expired),
            Some(_) => match self.gate.view() {
                GateView::Ready => Ok(inner.generation),
                GateView::CoolingDown { .. } => Err(StreamFault::RateLimited),
                GateView::Paused { .. } => Err(StreamFault::Paused),
            },
        }
    }

    /// Counts a failure no request showed the gate, as when a stream keeps
    /// failing to play. Sends nothing.
    pub fn count_failure(&self) {
        let mut inner = self.lock();
        self.gate.count_failure();
        self.changed(&mut inner);
    }

    /// The audio of the song `id`. Sends nothing without a usable session, or
    /// if `wanted` says no once it is this request's turn, and nothing more
    /// once it says no.
    pub async fn stream(
        &self,
        id: &str,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Stream, StreamFault> {
        let number = Some(id)
            .filter(|id| id.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|id| id.parse::<u64>().ok())
            .ok_or(StreamFault::BadId)?;
        let generation = self.ready_login()?;
        let mut turn = self.turn.take().await;
        if !wanted() {
            return Err(StreamFault::Superseded);
        }
        let run = Run {
            generation,
            wanted: &wanted,
            song: true,
            several: false,
            link: None,
        };
        let outcome = self.audio(&mut turn, run, number).await;
        // The requests may have changed the gate or ended the session.
        self.changed(&mut self.lock());
        Ok(outcome?)
    }

    /// The song's reply names the addresses to ask; the first that is there
    /// gives the audio.
    async fn audio(&self, turn: &mut Turn, run: Run<'_>, id: u64) -> Result<Stream, Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        let request = |session: &Session, client_id: &str| web::track(session, client_id, id);
        let parse = |body: &str| stream::candidates(body, id);
        // The lookup and the first address after it are one sequence.
        let chain = self.gate.chain();
        let lead = Run {
            link: Some(Link::Leads(chain)),
            ..run
        };
        let candidates = self
            .signed(turn, lead, &mut session, &request, &parse)
            .await?;
        let candidates = candidates.map_err(Failure::Barred)?;
        let mut follows = Some(Link::Follows(chain));
        for address in candidates {
            let request =
                |session: &Session, client_id: &str| web::media(session, client_id, &address);
            // Only the first: one asked after a refusal is spaced as usual.
            let run = Run {
                link: follows.take(),
                ..run
            };
            match self.ask(run, &session, &request, &stream::link).await {
                // The sign-in and the id have just worked, so a refusal is
                // about this address: the other form may still be had.
                Err(Failure::Gone | Failure::Refused) => continue,
                Err(other) => return Err(other),
                Ok(link) => {
                    let url = stream::audio_address(&link).ok_or(Failure::UnexpectedHost)?;
                    return Ok(Stream {
                        expires_at: stream::expiry(&url, self.clock.wall_ms()),
                        headers: vec![("user-agent".to_owned(), session.user_agent)],
                        url,
                    });
                }
            }
        }
        Err(Failure::Barred(Unplayable::Refused))
    }
}
