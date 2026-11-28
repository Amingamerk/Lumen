//! The end of a song: the next stream handed to the engine before its turn, and
//! what a pause during loading leaves behind. The watcher's own loop over a fake
//! resolver and a fake engine. Nothing here contacts YouTube.

use super::super::lock;
use super::ahead_tests::*;
use crate::audio::{FakeTracks, PlaybackStatus};
use crate::resolver::ResolveError;

#[tokio::test]
async fn a_pause_during_loading_and_a_failure_worth_a_retry_leaves_loading() {
    let rig = rig();
    rig.resolver.answer(Err(ResolveError::TimedOut));
    rig.resolver.answer(Ok(stream()));

    rig.watching(async {
        let list = FakeTracks::ids(1);
        rig.act(|p| p.play_list(list, 0).unwrap()).await;
        rig.act(|p| p.toggle_play()).await;
        rig.current_resolves().await;
        assert_eq!(status(&rig), PlaybackStatus::Paused);

        rig.act(|p| p.toggle_play()).await;
        // It is being tried again, and says so.
        assert_eq!(status(&rig), PlaybackStatus::Reconnecting);
        rig.pass(2 * SECOND).await;
        rig.current_arrives().await;

        assert_eq!(status(&rig), PlaybackStatus::Playing);
        assert_eq!(rig.asked(), ["v1", "v1"]);
    })
    .await;
}

fn status(rig: &Rig) -> PlaybackStatus {
    lock(&rig.player).state().status
}
