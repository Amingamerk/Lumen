use super::*;

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// What a recent search for `query` found. While nothing may be sent,
    /// nothing is shown either: the error says why.
    pub fn cached_results(&self, query: &str) -> Result<Option<Parsed>, ServiceError> {
        let mut inner = self.lock();
        self.ready(&mut inner)?;
        let now = self.gate.monotonic();
        let generation = inner.generation;
        inner.searches.follow(generation);
        Ok(inner.searches.get(query, SearchKind::Songs, now))
    }

    /// The songs matching `query`. Sends nothing if the query is blank, the
    /// answer is cached or `wanted` says no once it is this search's turn, and
    /// nothing more once it says no.
    pub async fn search_results(
        &self,
        query: &str,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Parsed, ServiceError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Parsed::NoResults);
        }
        if let Some(found) = self.cached_results(query)? {
            return Ok(found);
        }
        let mut turn = self.turn.take().await;
        if !wanted() {
            return Err(GateError::Superseded.into());
        }
        // The same query may have been answered while this one waited.
        if let Some(found) = self.cached_results(query)? {
            return Ok(found);
        }
        let run = Run {
            generation: self.lock().generation,
            wanted: &wanted,
            song: false,
            several: false,
            link: None,
        };
        let outcome = self.find(&mut turn, run, query).await;
        let mut inner = self.lock();
        // An answer that was paid for is kept, wanted or not.
        if let Ok(found) = &outcome {
            let now = self.gate.monotonic();
            inner
                .searches
                .put(run.generation, query, SearchKind::Songs, found.clone(), now);
        }
        // The requests may have changed the gate or ended the session.
        self.changed(&mut inner);
        drop(inner);
        Ok(outcome?)
    }

    async fn find(&self, turn: &mut Turn, run: Run<'_>, query: &str) -> Result<Parsed, Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        let request = |session: &Session, id: &str| web::search(session, id, query);
        let found = self
            .signed(turn, run, &mut session, &request, &songs)
            .await?;
        Ok(if found.is_empty() {
            Parsed::NoResults
        } else {
            Parsed::Found(Box::new(found))
        })
    }
}
