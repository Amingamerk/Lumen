//! The Windows media overlay and media keys: what is shown there, and what a key
//! asks of the player. Everything follows player state events.

mod smtc;

use std::path::PathBuf;

use uuid::Uuid;

use crate::audio::{PlaybackStatus, PlayerPosition, PlayerState};

pub use smtc::Smtc;

/// A key or overlay button press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}

/// The player command a key stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    TogglePlay,
    Next,
    Previous,
}

/// The song as the overlay shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub title: String,
    pub artists: String,
    pub duration_ms: u32,
    /// The cached picture on disk.
    pub art: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playback {
    pub playing: bool,
    pub position_ms: u32,
}

/// The overlay itself. A seam so tests need no window.
pub trait Backend {
    /// Replaces everything shown about the song.
    fn show(&mut self, metadata: &Metadata);
    fn playback(&mut self, playback: Playback);
    /// Nothing is current any more.
    fn clear(&mut self);
}

/// What a press asks of the player as it stands.
pub fn command_for(key: Key, status: PlaybackStatus) -> Option<Command> {
    let playing = is_playing(status);
    match key {
        Key::Toggle => Some(Command::TogglePlay),
        // Windows may press the one that already holds.
        Key::Play => (!playing).then_some(Command::TogglePlay),
        Key::Pause => playing.then_some(Command::TogglePlay),
        Key::Next => Some(Command::Next),
        Key::Previous => Some(Command::Previous),
    }
}

/// Whether sound is coming, or about to.
fn is_playing(status: PlaybackStatus) -> bool {
    matches!(
        status,
        PlaybackStatus::Playing | PlaybackStatus::Loading | PlaybackStatus::Reconnecting
    )
}

/// Keeps the backend in step with the player.
pub struct Overlay<B> {
    backend: B,
    /// Of the latest state taken up: events can arrive out of order.
    revision: u64,
    shown: Option<Shown>,
}

/// What the backend was last told.
struct Shown {
    track: Uuid,
    metadata: Metadata,
    playback: Playback,
}

impl<B: Backend> Overlay<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            revision: 0,
            shown: None,
        }
    }

    #[cfg(test)]
    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Takes up a new state. Returns the song whose picture is to be fetched:
    /// again with each change until it is there. The art cache shares fetches
    /// under way and leaves a failed picture alone for a while.
    pub fn changed(&mut self, state: &PlayerState) -> Option<Uuid> {
        if state.revision < self.revision {
            return None;
        }
        self.revision = state.revision;
        let Some(current) = &state.current else {
            if self.shown.take().is_some() {
                self.backend.clear();
            }
            return None;
        };
        let track = &current.track;
        let before = self.shown.take();
        let same = before.as_ref().filter(|shown| shown.track == track.id);
        let metadata = Metadata {
            title: track.title.clone(),
            artists: track.artists.join(", "),
            duration_ms: track.duration_ms,
            art: same.and_then(|shown| shown.metadata.art.clone()),
        };
        let playback = Playback {
            // Windows moves the timeline on while playing, so not before
            // there is sound.
            playing: state.status == PlaybackStatus::Playing,
            position_ms: state.position_ms,
        };
        let show = same.is_none_or(|shown| shown.metadata != metadata);
        if show {
            self.backend.show(&metadata);
        }
        // Showing a song resets its timeline, so the playback follows it.
        if show || same.is_none_or(|shown| shown.playback != playback) {
            self.backend.playback(playback);
        }
        let wants_art = track.has_art && metadata.art.is_none();
        self.shown = Some(Shown {
            track: track.id,
            metadata,
            playback,
        });
        wants_art.then_some(track.id)
    }

    pub fn position(&mut self, position: PlayerPosition) {
        // It belongs to the state with the same revision.
        if position.revision != self.revision {
            return;
        }
        if let Some(shown) = &mut self.shown {
            shown.playback.position_ms = position.position_ms;
            self.backend.playback(shown.playback);
        }
    }

    /// The picture of the song `track` is on disk.
    pub fn art(&mut self, track: Uuid, file: PathBuf) {
        let Some(shown) = self.shown.as_mut().filter(|shown| shown.track == track) else {
            return;
        };
        shown.metadata.art = Some(file);
        self.backend.show(&shown.metadata);
        self.backend.playback(shown.playback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::NowPlaying;
    use crate::catalog::TrackRow;

    /// What the backend was told, in order.
    #[derive(Debug, PartialEq, Eq)]
    enum Told {
        Show(Metadata),
        Playback(Playback),
        Clear,
    }

    #[derive(Default)]
    struct Recording(Vec<Told>);

    impl Backend for Recording {
        fn show(&mut self, metadata: &Metadata) {
            self.0.push(Told::Show(metadata.clone()));
        }

        fn playback(&mut self, playback: Playback) {
            self.0.push(Told::Playback(playback));
        }

        fn clear(&mut self) {
            self.0.push(Told::Clear);
        }
    }

    fn state(revision: u64, track: u128) -> PlayerState {
        PlayerState {
            revision,
            status: PlaybackStatus::Playing,
            current: Some(NowPlaying {
                key: 1,
                track: TrackRow {
                    id: Uuid::from_u128(track),
                    title: format!("Track {track}"),
                    artists: vec!["Mira Sol".to_owned(), "Oda".to_owned()],
                    album: None,
                    duration_ms: 200_000,
                    has_art: true,
                    sources: Vec::new(),
                },
                autoplay: false,
            }),
            position_ms: 0,
            duration_ms: 200_000,
            volume: 80,
            can_next: true,
            can_previous: true,
            upcoming: 0,
            history: 0,
            queue_revision: 1,
            shuffle: false,
            repeat: crate::queue::Repeat::Off,
            error: None,
            skipped: None,
        }
    }

    fn shown(overlay: &Overlay<Recording>) -> Vec<&Metadata> {
        let told = overlay.backend().0.iter();
        told.filter_map(|told| match told {
            Told::Show(metadata) => Some(metadata),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn the_picture_is_asked_for_until_it_arrives_and_then_shown() {
        let mut overlay = Overlay::new(Recording::default());

        assert_eq!(overlay.changed(&state(1, 1)), Some(Uuid::from_u128(1)));
        // The first fetch came to nothing: the next change asks again.
        assert_eq!(overlay.changed(&state(2, 1)), Some(Uuid::from_u128(1)));
        overlay.art(Uuid::from_u128(1), PathBuf::from("one.jpg"));
        assert_eq!(overlay.changed(&state(3, 1)), None);

        let all = shown(&overlay);
        assert_eq!(all.len(), 2, "an unchanged song is not shown again");
        assert_eq!(all[1].art, Some(PathBuf::from("one.jpg")));
        assert_eq!(all[1].artists, "Mira Sol, Oda");
    }

    #[test]
    fn a_late_picture_of_another_song_is_dropped() {
        let mut overlay = Overlay::new(Recording::default());
        overlay.changed(&state(1, 1));
        overlay.changed(&state(2, 2));

        overlay.art(Uuid::from_u128(1), PathBuf::from("one.jpg"));

        let all = shown(&overlay);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].art, None);
    }

    #[test]
    fn position_events_move_the_overlay_and_old_news_does_not() {
        let mut overlay = Overlay::new(Recording::default());
        overlay.changed(&state(5, 1));
        overlay.position(PlayerPosition {
            revision: 5,
            position_ms: 3_000,
        });
        let told = overlay.backend().0.len();

        overlay.changed(&state(4, 2));
        overlay.position(PlayerPosition {
            revision: 4,
            position_ms: 9_000,
        });

        assert_eq!(overlay.backend().0.len(), told);
        assert_eq!(
            overlay.backend().0.last(),
            Some(&Told::Playback(Playback {
                playing: true,
                position_ms: 3_000
            }))
        );
    }

    #[test]
    fn the_timeline_stands_still_until_there_is_sound() {
        let mut overlay = Overlay::new(Recording::default());

        for (revision, status, playing) in [
            (1, PlaybackStatus::Loading, false),
            (2, PlaybackStatus::Playing, true),
            (3, PlaybackStatus::Reconnecting, false),
        ] {
            let mut next = state(revision, 1);
            next.status = status;
            overlay.changed(&next);

            assert_eq!(
                overlay.backend().0.last(),
                Some(&Told::Playback(Playback {
                    playing,
                    position_ms: 0
                })),
                "{status:?}"
            );
        }
    }

    #[test]
    fn keys_ask_only_for_what_changes_something() {
        use PlaybackStatus::{Error, Loading, Paused, Playing};
        let toggle = Some(Command::TogglePlay);

        for (key, status, wanted) in [
            (Key::Play, Paused, toggle),
            (Key::Play, Error, toggle),
            (Key::Play, Playing, None),
            (Key::Play, Loading, None),
            (Key::Pause, Playing, toggle),
            (Key::Pause, Paused, None),
            (Key::Toggle, Playing, toggle),
            (Key::Next, Paused, Some(Command::Next)),
            (Key::Previous, Playing, Some(Command::Previous)),
        ] {
            assert_eq!(command_for(key, status), wanted, "{key:?} while {status:?}");
        }
    }
}
