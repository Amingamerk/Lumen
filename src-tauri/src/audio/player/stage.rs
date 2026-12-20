//! How far a song has come on its way to being heard, for the UI to show. Each
//! step is one the resolver or the engine has really taken.

use super::*;

impl<E: Engine> Player<E> {
    /// The stage of a song that is loading or reconnecting; none otherwise.
    pub(super) fn loading_stage(&self, status: PlaybackStatus) -> Option<LoadingStage> {
        let under_way = matches!(
            status,
            PlaybackStatus::Loading | PlaybackStatus::Reconnecting
        );
        under_way.then(|| match &self.direct {
            // libmpv opens what it is given at once. The web player has to
            // start first, and says when it has.
            Some(Direct {
                media: Some(Media::File(_) | Media::Stream { .. }),
                ..
            }) => LoadingStage::Opening,
            Some(direct) => direct.reached.unwrap_or(LoadingStage::Resolving),
            None => LoadingStage::Resolving,
        })
    }

    /// The stream of the attempt `key` is known, but its URL does not work
    /// before `ready_at_ms`. A stale one changes nothing.
    pub fn stream_waits(&mut self, key: u32, ready_at_ms: u64) -> Option<PlayerState> {
        let wanted = self.awaits(key);
        self.reach(wanted, LoadingStage::Waiting { ready_at_ms })
    }

    /// As [`Self::stream_waits`], for the fetch `ticket`.
    pub fn fetch_waits(&mut self, ticket: u32, ready_at_ms: u64) -> Option<PlayerState> {
        let wanted = self.awaits_fetch(ticket);
        self.reach(wanted, LoadingStage::Waiting { ready_at_ms })
    }

    /// The web player is up and opens its song. Said once per load.
    pub(super) fn web_opens(&mut self) -> Option<PlayerState> {
        let wanted = self.on_web()
            && self.phase == Phase::Loading
            && self.direct.as_ref().is_some_and(|d| d.reached.is_none());
        self.reach(wanted, LoadingStage::Opening)
    }

    fn reach(&mut self, wanted: bool, stage: LoadingStage) -> Option<PlayerState> {
        let direct = self.direct.as_mut().filter(|_| wanted)?;
        direct.reached = Some(stage);
        Some(self.commit())
    }
}

#[cfg(test)]
mod tests;
