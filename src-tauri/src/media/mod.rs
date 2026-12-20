//! The Windows media overlay and media keys: what is shown there, and what a key
//! asks of the player. Everything follows player state events.

mod identity;
mod smtc;

use std::path::PathBuf;
use std::time::Duration;

use uuid::Uuid;

use crate::audio::{PlaybackStatus, PlayerPosition, PlayerState};

pub use identity::{keep_icon, name_process};
pub use smtc::Smtc;

/// A key or overlay button press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    /// The overlay's seek bar: to this place in the song.
    Seek(Duration),
}

/// The player command a key stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    TogglePlay,
    Next,
    Previous,
    SeekTo(Duration),
}

/// The song as the overlay shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub title: String,
    pub artists: String,
    pub duration_ms: u32,
    /// The picture on disk: the song's own, or the app's icon.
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
        // Windows may press the one that already holds. Before there is sound
        // the overlay reads as paused and its button sends Play: that pauses.
        Key::Play => (status != PlaybackStatus::Playing).then_some(Command::TogglePlay),
        Key::Pause => playing.then_some(Command::TogglePlay),
        Key::Next => Some(Command::Next),
        Key::Previous => Some(Command::Previous),
        Key::Seek(to) => Some(Command::SeekTo(to)),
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
    /// Stands in for a picture: an overlay told of none keeps the last one.
    icon: Option<PathBuf>,
    /// Of the latest state taken up: events can arrive out of order.
    revision: u64,
    shown: Option<Shown>,
}

/// What the backend was last told.
struct Shown {
    track: Uuid,
    metadata: Metadata,
    playback: Playback,
    /// Whether the picture shown is the song's own.
    has_picture: bool,
}

impl<B: Backend> Overlay<B> {
    /// `icon` is the picture of a song that has none.
    pub fn new(backend: B, icon: Option<PathBuf>) -> Self {
        Self {
            backend,
            icon,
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
        let own = same.filter(|shown| shown.has_picture);
        let has_picture = own.is_some();
        let metadata = Metadata {
            title: track.title.clone(),
            artists: track.artists.join(", "),
            duration_ms: track.duration_ms,
            art: own.map_or_else(|| self.icon.clone(), |shown| shown.metadata.art.clone()),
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
        let wants_art = track.has_art && !has_picture;
        self.shown = Some(Shown {
            track: track.id,
            metadata,
            playback,
            has_picture,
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
        shown.has_picture = true;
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
            loading_stage: None,
            current: Some(NowPlaying {
                key: 1,
                track: TrackRow {
                    id: Uuid::from_u128(track),
                    title: format!("Track {track}"),
                    artists: vec!["Mira Sol".to_owned(), "Oda".to_owned()],
                    album: None,
                    duration_ms: 200_000,
                    has_art: true,
                    unmatched: false,
                    unplayable: None,
                    sources: Vec::new(),
                    added_at: None,
                },
                autoplay: false,
                alone: false,
            }),
            service: None,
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
        let mut overlay = Overlay::new(Recording::default(), None);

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
        let mut overlay = Overlay::new(Recording::default(), None);
        overlay.changed(&state(1, 1));
        overlay.changed(&state(2, 2));

        overlay.art(Uuid::from_u128(1), PathBuf::from("one.jpg"));

        let all = shown(&overlay);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].art, None);
    }

    #[test]
    fn a_song_without_a_picture_replaces_the_last_one_with_the_icon() {
        let icon = PathBuf::from("icon.png");
        let mut overlay = Overlay::new(Recording::default(), Some(icon.clone()));
        overlay.changed(&state(1, 1));
        overlay.art(Uuid::from_u128(1), PathBuf::from("one.jpg"));
        let mut bare = state(2, 2);
        bare.current.as_mut().unwrap().track.has_art = false;

        assert_eq!(overlay.changed(&bare), None);
        // The first song's fetch ends late.
        overlay.art(Uuid::from_u128(1), PathBuf::from("one.jpg"));

        assert_eq!(shown(&overlay).last().unwrap().art, Some(icon));
    }

    #[test]
    fn the_icon_stands_in_until_the_picture_arrives() {
        let icon = PathBuf::from("icon.png");
        let mut overlay = Overlay::new(Recording::default(), Some(icon.clone()));

        assert_eq!(overlay.changed(&state(1, 1)), Some(Uuid::from_u128(1)));
        assert_eq!(overlay.changed(&state(2, 1)), Some(Uuid::from_u128(1)));
        overlay.art(Uuid::from_u128(1), PathBuf::from("one.jpg"));
        assert_eq!(overlay.changed(&state(3, 1)), None);

        let art: Vec<_> = shown(&overlay).iter().map(|m| m.art.clone()).collect();
        assert_eq!(art, [Some(icon), Some(PathBuf::from("one.jpg"))]);
    }

    #[test]
    fn position_events_move_the_overlay_and_old_news_does_not() {
        let mut overlay = Overlay::new(Recording::default(), None);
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
        let mut overlay = Overlay::new(Recording::default(), None);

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
        use PlaybackStatus::{Error, Loading, Paused, Playing, Reconnecting};
        let toggle = Some(Command::TogglePlay);

        for (key, status, wanted) in [
            (Key::Play, Paused, toggle),
            (Key::Play, Error, toggle),
            (Key::Play, Playing, None),
            // The overlay reads as paused then, so Play is all it sends.
            (Key::Play, Loading, toggle),
            (Key::Play, Reconnecting, toggle),
            (Key::Pause, Loading, toggle),
            (Key::Pause, Reconnecting, toggle),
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
