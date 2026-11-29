//! A Queue that mixes YouTube Music and SoundCloud songs: the watcher's own loop
//! over a fake resolver per service. Nothing here contacts either.

use super::ahead_tests::{Rig, rig_with, stream};
use crate::audio::FakeTracks;
use crate::catalog::SourceRef;
use crate::resolver::ByService;
use crate::resolver::testing::FakeResolver;
use crate::sources::soundcloud::testing::{TOKEN, session};

type Mixed = ByService<FakeResolver, FakeResolver>;

/// Tracks 1 to 3, the second known to SoundCloud only.
fn mixed() -> Rig<Mixed> {
    let tracks = FakeTracks::of(3);
    let mut second = FakeTracks::track(2);
    second.sources = vec![SourceRef::soundcloud("42")];
    tracks.add(second);
    rig_with(tracks, |_, _| ByService {
        youtube: FakeResolver::default(),
        soundcloud: FakeResolver::default(),
    })
}

#[tokio::test]
async fn a_mixed_queue_resolves_each_song_ahead_with_its_own_backend() {
    let rig = mixed();
    for _ in 0..4 {
        rig.resolver.youtube.answer(Ok(stream()));
        rig.resolver.soundcloud.answer(Ok(stream()));
    }

    rig.watching(async {
        rig.start(3).await;

        assert_eq!(
            rig.resolver.youtube.resolved(),
            [SourceRef::youtube("v1"), SourceRef::youtube("v3")]
        );
        assert_eq!(
            rig.resolver.soundcloud.resolved(),
            [SourceRef::soundcloud("42")]
        );
        assert_eq!(rig.player.lock().unwrap().state().skipped, None);
    })
    .await;
}

fn answer_both(rig: &Rig<Mixed>) {
    for _ in 0..4 {
        rig.resolver.youtube.answer(Ok(stream()));
        rig.resolver.soundcloud.answer(Ok(stream()));
    }
}

#[tokio::test]
async fn with_soundcloud_signed_out_youtube_songs_are_still_resolved_ahead() {
    let rig = mixed();
    answer_both(&rig);
    rig.soundcloud.disconnect().unwrap();

    rig.watching(async {
        rig.start(3).await;

        assert_eq!(
            rig.resolver.youtube.resolved(),
            [SourceRef::youtube("v1"), SourceRef::youtube("v3")]
        );
        assert_eq!(rig.resolver.soundcloud.resolved(), []);
    })
    .await;
}

#[tokio::test]
async fn a_soundcloud_song_plays_with_youtube_music_signed_out() {
    let rig = mixed();
    answer_both(&rig);
    rig.youtube.disconnect(|_| {}).unwrap();

    rig.watching(async {
        let list = FakeTracks::ids(3);
        rig.act(|p| p.play_list(list, 1).unwrap()).await;
        rig.current_arrives().await;

        assert_eq!(rig.engine.fake().loads.len(), 1);
        assert_eq!(
            rig.resolver.soundcloud.resolved(),
            [SourceRef::soundcloud("42")]
        );
    })
    .await;
}

#[tokio::test]
async fn a_soundcloud_song_without_a_sign_in_says_so_and_asks_nothing() {
    let rig = mixed();
    rig.soundcloud.disconnect().unwrap();

    rig.watching(async {
        let list = FakeTracks::ids(3);
        rig.act(|p| p.play_list(list, 1).unwrap()).await;

        let state = rig.player.lock().unwrap().state();
        assert_eq!(
            state.error.as_deref(),
            Some("Lumen could not play “Track 2”: not signed in to SoundCloud.")
        );
        assert_eq!(rig.waiting(), 0);
    })
    .await;
}

#[tokio::test]
async fn a_soundcloud_account_change_drops_what_was_resolved_ahead() {
    let rig = mixed();
    answer_both(&rig);

    rig.watching(async {
        rig.start(3).await;
        assert_eq!(rig.resolver.soundcloud.resolved().len(), 1);

        let attempt = rig.soundcloud.begin_login();
        let session = session(TOKEN);
        rig.soundcloud.complete_login(attempt, &session).unwrap();
        rig.settle().await;

        // Asked again for the new sign-in.
        assert_eq!(rig.resolver.soundcloud.resolved().len(), 2);
    })
    .await;
}
