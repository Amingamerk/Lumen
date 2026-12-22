//! The unfinished import at launch: nothing in the first minute, unless the
//! user asks.

use tokio::time::{Instant, sleep};

use super::*;
use crate::sources::background::{Round, START_DELAY};
use crate::sources::launch::LAUNCH_WAIT;

/// What the state says while the launch's start waits.
const WAITS: &str = "Lumen goes on with it a minute after it starts";
const SECOND: Duration = Duration::from_secs(1);

fn waits() -> ImportState {
    let message = WAITS.to_owned();
    ImportState::Stopped { message }
}

/// An app started with an import left unfinished: two songs of it to read.
fn unfinished() -> (Fixture, Service) {
    let f = fixture();
    f.log_in();
    let again = f.restarted();
    (f, again)
}

impl Fixture {
    /// The replies that complete an import of one page.
    fn rest_of_the_import(&self) {
        self.token_flow();
        self.page(1, &[1]);
        self.no_playlists();
    }

    /// The replies of a run that stops at its first page.
    fn a_run_that_fails(&self) {
        self.token_flow();
        self.reply(500, "");
    }
}

#[tokio::test(start_paused = true)]
async fn an_unfinished_import_sends_nothing_for_the_first_minute() {
    let (f, again) = unfinished();
    f.rest_of_the_import();
    let started = Instant::now();

    tokio::join!(again.resume_at_launch(), async {
        sleep(LAUNCH_WAIT - SECOND).await;
        assert_eq!(f.http.sent(), 0);
        let status = again.status();
        assert_eq!(status.state, waits());
        // Neither an update nor the quiet one starts beside the waiting import.
        assert!(!status.updatable);
    });

    assert_eq!(started.elapsed(), LAUNCH_WAIT);
    assert_eq!(again.status().state, ImportState::Done);
    assert_eq!(f.titles(), ["Song 1"]);
}

#[tokio::test(start_paused = true)]
async fn the_quiet_update_does_not_start_beside_a_waiting_import() {
    let (f, again) = unfinished();
    // Something is imported already, so an update would have work.
    f.lasting_token_flow();
    f.page(3, &[1]);
    f.reply(500, "");
    again.run().await;
    let sent = f.http.sent();
    let again = f.restarted();
    f.rest_of_the_import();

    tokio::join!(again.resume_at_launch(), async {
        sleep(START_DELAY).await;
        let mut round = Round::new(|| true, Duration::ZERO);
        assert!(!round.update(&again).await);
        assert_eq!(f.http.sent(), sent);
    });
}

#[tokio::test(start_paused = true)]
async fn an_import_the_user_starts_goes_on_at_once_and_is_not_started_again() {
    let (f, again) = unfinished();
    f.a_run_that_fails();
    // What a second start would take.
    f.rest_of_the_import();
    let started = Instant::now();

    tokio::join!(again.resume_at_launch(), async {
        sleep(10 * SECOND).await;
        again.run().await;
        assert_eq!(started.elapsed(), 10 * SECOND);
        assert_eq!(f.http.sent(), 5);
    });

    // Nothing retries what failed.
    assert_eq!(f.http.sent(), 5);
    assert!(matches!(again.status().state, ImportState::Stopped { .. }));
    assert_ne!(again.status().state, waits());
}

#[tokio::test(start_paused = true)]
async fn a_cancel_or_a_sign_in_within_the_minute_ends_the_waiting_start() {
    for sign_in in [false, true] {
        let (f, again) = unfinished();
        f.rest_of_the_import();

        tokio::join!(again.resume_at_launch(), async {
            sleep(10 * SECOND).await;
            if sign_in {
                // What follows it is run by the one who opened the login.
                let attempt = again.begin_login();
                assert!(again.complete_login(attempt, &session(COOKIE)).unwrap());
            } else {
                again.cancel().unwrap();
                assert_eq!(again.status().state, ImportState::Idle);
            }
        });

        assert_eq!(f.http.sent(), 0, "sign_in {sign_in}");
    }
}

#[tokio::test(start_paused = true)]
async fn closing_within_the_minute_leaves_the_import_for_the_next_start_to_wait_for() {
    let (f, again) = unfinished();
    f.rest_of_the_import();
    tokio::select! {
        () = again.resume_at_launch() => unreachable!("closed before it ran"),
        () = sleep(30 * SECOND) => {}
    }
    assert_eq!(f.http.sent(), 0);
    let next = f.restarted();
    let started = Instant::now();

    tokio::join!(next.resume_at_launch(), async {
        sleep(LAUNCH_WAIT - SECOND).await;
        assert_eq!(f.http.sent(), 0);
    });

    assert_eq!(started.elapsed(), LAUNCH_WAIT);
    assert_eq!(next.status().state, ImportState::Done);
}

#[tokio::test(start_paused = true)]
async fn a_paused_gate_is_said_at_once_and_nothing_is_started() {
    let (f, again) = unfinished();
    f.a_run_that_fails();
    f.a_run_that_fails();
    f.a_run_that_fails();
    for _ in 0..3 {
        again.run().await;
    }
    assert!(again.paused());
    let sent = f.http.sent();
    let next = f.restarted();
    let started = Instant::now();

    next.resume_at_launch().await;

    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(next.status().state, ImportState::Paused);
    assert_eq!(f.http.sent(), sent);
}

#[tokio::test(start_paused = true)]
async fn a_cool_down_is_said_as_it_is_and_outlasts_the_wait() {
    let (f, again) = unfinished();
    f.lasting_token_flow();
    f.page(3, &[1]);
    for _ in 0..3 {
        f.reply(429, "");
    }
    again.run().await;
    let sent = f.http.sent();
    let next = f.restarted();
    f.lasting_token_flow();
    f.page(3, &[2]);
    f.page(3, &[3]);
    f.no_playlists();
    let slept = f.slept();

    tokio::join!(next.resume_at_launch(), async {
        sleep(SECOND).await;
        let state = next.status().state;
        assert!(
            matches!(state, ImportState::CoolingDown { .. }),
            "{state:?}"
        );
        assert_eq!(f.http.sent(), sent);
    });

    // The run waited out what was left of it before it asked.
    assert!(f.slept() - slept >= Duration::from_secs(3_600));
    assert_eq!(next.status().state, ImportState::Done);
}
