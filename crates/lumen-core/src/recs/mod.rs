//! What plays when the Queue runs out: songs of the library, picked by the
//! user's own listening. Nothing here sends a request or plays audio.

use std::collections::HashSet;
use std::time::Duration;

use uuid::Uuid;

mod copy;
mod discover;
mod home;
mod live;
mod radio;
#[cfg(any(test, feature = "test-support"))]
mod stand_in;
mod taste;

pub use copy::SharedCopy;
pub use discover::rows as discover_rows;
pub use home::{Logins, rows as home_rows};
pub use live::LibraryRecommender;
pub use radio::{Offered, Seed, pick_with_tail as radio_with_tail, refill_with_tail};
#[cfg(any(test, feature = "test-support"))]
pub use stand_in::StaticRecommender;
use taste::WEIGHTS;

/// How many of the Queue's latest history entries a pick is told of.
pub const RECENT_HISTORY: usize = 20;

/// A song moved on from with less than this listened was skipped.
pub fn skip_under() -> Duration {
    Duration::from_millis(WEIGHTS.skip_under_ms)
}

/// What a pick is to stay close to. A song relates to it if it is by an artist
/// of one of `songs`, or is one of those `offered`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Near<'a> {
    /// Songs heard lately, or playing, that the user queued or a service
    /// offered.
    pub songs: &'a [Uuid],
    /// Library ids of the songs a service has offered for a seed.
    pub offered: Option<&'a HashSet<Uuid>>,
}

/// The seam the player asks for the next autoplay Track.
pub trait Recommender: Send {
    /// A Track to put after the Queue's last one: never `current` or one of
    /// `upcoming`. `history` is what the Queue holds before `current`, oldest
    /// first. `None` when there is nothing else to play.
    ///
    /// The player asks while it holds its lock, so this must not wait for a
    /// database or a service.
    fn recommend(&self, history: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid>;

    /// Picks with only recently played entries held back, while `tail` still
    /// governs artist spacing, and songs that relate to `near` before any
    /// other. Simpler recommenders may treat the whole tail as their history.
    fn recommend_with_tail(
        &self,
        _recently_played: &[Uuid],
        tail: &[Uuid],
        current: Uuid,
        upcoming: &[Uuid],
        _near: Near<'_>,
    ) -> Option<Uuid> {
        self.recommend(tail, current, upcoming)
    }

    /// The Track `id` started to sound. A Recommender that reads the library
    /// behind the player may not have this play yet.
    fn heard(&self, _: Uuid) {}

    /// Remembers a pick that could not start, for the lifetime of this player.
    fn failed_pick(&self, _: Uuid) {}
}

/// Picks nothing: there is no library to pick from.
pub struct NoPicks;

impl Recommender for NoPicks {
    fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
        None
    }
}
