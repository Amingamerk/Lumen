//! The quiet update of the library: what runs now and then without the user,
//! one service at a time. It only asks a service for what an update asks, and
//! never anything that needs the user (a login window).
//!
//! A round is due [`EVERY`] plus a random part after the last one, whose time
//! is kept in the library, and only if Lumen was used since.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

use crate::library::Library;

/// The least time between the starts of two rounds.
pub const EVERY: Duration = Duration::from_secs(3 * 60 * 60);
/// The most the random part adds to it.
pub const SPREAD: Duration = Duration::from_secs(30 * 60);
/// Waited before every round: after a start it keeps clear of the window
/// showing, after a long absence of the first thing the user does. Use that
/// comes while it runs does not start it over.
pub const START_DELAY: Duration = Duration::from_secs(20);
/// The time of the last round, in Unix ms.
const LAST_ROUND: &str = "auto_update_last_round";

/// Whether the command named `command` says the user did something. The UI
/// sends the others with nobody there: it reads again when the library or the
/// player changes, and asks once at start what it missed.
pub fn is_user_action(command: &str) -> bool {
    !(command.starts_with("get_") || command.starts_with("is_") || command == "take_backup_problem")
}

/// Whether Lumen was used since the last round: a song played, or the user did
/// something. A new launch counts, as the user opened Lumen.
pub struct Activity {
    used: AtomicBool,
    playing: AtomicBool,
    noted: Notify,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            used: AtomicBool::new(true),
            playing: AtomicBool::new(false),
            noted: Notify::new(),
        }
    }
}

impl Activity {
    /// The user did something.
    pub fn used(&self) {
        self.used.store(true, Ordering::SeqCst);
        self.noted.notify_one();
    }

    /// The UI sent the command named `name`.
    pub fn command(&self, name: &str) {
        if is_user_action(name) {
            self.used();
        }
    }

    /// The player changed, and a song is or is not playing now.
    pub fn playing(&self, playing: bool) {
        self.playing.store(playing, Ordering::SeqCst);
        if playing {
            self.used();
        }
    }

    async fn wait_for_use(&self) {
        while !self.used.load(Ordering::SeqCst) {
            self.noted.notified().await;
        }
    }
}

/// What the time and the use say about a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Run,
    /// Too soon: this much of the wait is left.
    Wait(Duration),
    /// Due, but Lumen was not used since the last round.
    Unused,
    /// The last round lies ahead, so the time since it is unknown.
    ClockSetBack,
}

/// The time between two rounds, for the random part drawn for it.
pub fn interval(random: u64) -> Duration {
    let spread = u64::try_from(SPREAD.as_millis()).unwrap_or(u64::MAX);
    EVERY + Duration::from_millis(random % (spread + 1))
}

/// Whether a round is due at `now_ms`, the last one having started at
/// `last_round_ms`.
pub fn turn(now_ms: u64, last_round_ms: Option<u64>, used: bool, random: u64) -> Turn {
    if let Some(last) = last_round_ms {
        let Some(since) = now_ms.checked_sub(last) else {
            return Turn::ClockSetBack;
        };
        let left = interval(random).saturating_sub(Duration::from_millis(since));
        if !left.is_zero() {
            return Turn::Wait(left);
        }
    }
    if used { Turn::Run } else { Turn::Unused }
}

/// Takes the round if it is due. Its time is kept before anything is asked, so
/// a crash cannot repeat it; a library that cannot keep the time starts none.
/// A clock that was set back counts the wait from now on.
fn claim(library: &Library, activity: &Activity, random: u64) -> Turn {
    let not_now = Turn::Wait(interval(random));
    let now = library.now_ms();
    let Ok(last) = library.setting(LAST_ROUND) else {
        return not_now;
    };
    let last = last.and_then(|at| at.parse().ok());
    // A song still playing has been playing since the last round too.
    let playing = activity.playing.load(Ordering::SeqCst);
    let used = playing || activity.used.load(Ordering::SeqCst);
    let turn = turn(now, last, used, random);
    if matches!(turn, Turn::Run | Turn::ClockSetBack)
        && library.set_setting(LAST_ROUND, &now.to_string()).is_err()
    {
        return not_now;
    }
    if turn == Turn::Run {
        activity.used.store(playing, Ordering::SeqCst);
    }
    turn
}

/// Runs `round` each time one is due, for as long as it is polled. `random`
/// draws the part added to each wait.
pub async fn keep_up<R: Future<Output = ()>>(
    library: &Library,
    activity: &Activity,
    enabled: impl Fn() -> bool,
    random: impl Fn() -> u64,
    mut round: impl FnMut() -> R,
) {
    let mut part = random();
    loop {
        tokio::time::sleep(START_DELAY).await;
        if !enabled() {
            tokio::time::sleep(EVERY).await;
            continue;
        }
        match claim(library, activity, part) {
            Turn::Run => {
                round().await;
                part = random();
                // Also the least wait within one run, whatever the clock does.
                tokio::time::sleep(interval(part)).await;
            }
            Turn::Wait(left) => tokio::time::sleep(left).await,
            Turn::ClockSetBack => tokio::time::sleep(interval(part)).await,
            Turn::Unused => activity.wait_for_use().await,
        }
    }
}

/// A service whose library part can be brought up to date without the user.
pub trait Quiet {
    /// Whether an update may start now with nothing asked of the user: something
    /// is imported, nothing runs, and a sign-in that works is not cooling down,
    /// paused or expired.
    fn ready(&self) -> bool;

    /// Brings the library in step with the service, as the user's own update
    /// does. How it ended is shown as the service's import state.
    fn update(&self) -> impl Future<Output = ()> + Send;
}

/// One round over the services: each is given its turn after the one before it
/// has ended, with a pause between two that ran, so that no two are asked at once.
pub struct Round<E> {
    enabled: E,
    spacing: Duration,
    ran: bool,
}

impl<E: Fn() -> bool> Round<E> {
    /// A round that goes on only while `enabled` says yes.
    pub fn new(enabled: E, spacing: Duration) -> Self {
        Self {
            enabled,
            spacing,
            ran: false,
        }
    }

    /// Updates `service` if the switch is on and it is ready, after the pause
    /// that follows a service which ran. Says whether it did.
    pub async fn update(&mut self, service: &impl Quiet) -> bool {
        if !self.go(service) {
            return false;
        }
        if self.ran {
            tokio::time::sleep(self.spacing).await;
            // Things change in a pause: the user may have turned it off, or
            // started an update of their own.
            if !self.go(service) {
                return false;
            }
        }
        service.update().await;
        self.ran = true;
        true
    }

    fn go(&self, service: &impl Quiet) -> bool {
        (self.enabled)() && service.ready()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::AtomicI64;
    use std::sync::{Arc, Mutex};

    use rusqlite::Connection;

    use super::*;
    use crate::library::WallClock;
    use crate::library::testing::START_MS;

    /// A service that notes when it ran, and may change the world while it does.
    struct Fake<'a> {
        name: &'static str,
        ready: AtomicBool,
        log: &'a Mutex<Vec<&'static str>>,
        during: Box<dyn Fn() + Send + Sync + 'a>,
    }

    impl<'a> Fake<'a> {
        fn new(name: &'static str, log: &'a Mutex<Vec<&'static str>>) -> Self {
            Self {
                name,
                ready: AtomicBool::new(true),
                log,
                during: Box::new(|| {}),
            }
        }
    }

    impl Quiet for Fake<'_> {
        fn ready(&self) -> bool {
            self.ready.load(Ordering::SeqCst)
        }

        fn update(&self) -> impl Future<Output = ()> + Send {
            self.log.lock().unwrap().push(self.name);
            (self.during)();
            async {}
        }
    }

    #[tokio::test]
    async fn services_are_updated_one_after_the_other_in_order() {
        let log = Mutex::new(Vec::new());
        let (a, b, c) = (
            Fake::new("a", &log),
            Fake::new("b", &log),
            Fake::new("c", &log),
        );
        let mut round = Round::new(|| true, Duration::ZERO);

        assert!(round.update(&a).await);
        assert!(round.update(&b).await);
        assert!(round.update(&c).await);

        assert_eq!(*log.lock().unwrap(), ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn a_service_that_is_not_ready_is_skipped_and_the_others_go_on() {
        let log = Mutex::new(Vec::new());
        let (a, b, c) = (
            Fake::new("a", &log),
            Fake::new("b", &log),
            Fake::new("c", &log),
        );
        b.ready.store(false, Ordering::SeqCst);
        let mut round = Round::new(|| true, Duration::ZERO);

        assert!(round.update(&a).await);
        assert!(!round.update(&b).await);
        assert!(round.update(&c).await);

        assert_eq!(*log.lock().unwrap(), ["a", "c"]);
    }

    #[tokio::test]
    async fn nothing_runs_while_the_switch_is_off() {
        let log = Mutex::new(Vec::new());
        let a = Fake::new("a", &log);
        let mut round = Round::new(|| false, Duration::ZERO);

        assert!(!round.update(&a).await);

        assert!(log.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn turning_the_switch_off_in_the_middle_ends_the_round() {
        let log = Mutex::new(Vec::new());
        let on = AtomicBool::new(true);
        let mut a = Fake::new("a", &log);
        a.during = Box::new(|| on.store(false, Ordering::SeqCst));
        let b = Fake::new("b", &log);
        let mut round = Round::new(
            || on.load(std::sync::atomic::Ordering::SeqCst),
            Duration::ZERO,
        );

        assert!(round.update(&a).await);
        assert!(!round.update(&b).await);

        assert_eq!(*log.lock().unwrap(), ["a"]);
    }

    #[tokio::test]
    async fn a_pause_separates_two_services_that_ran_and_is_not_kept_for_one_that_did_not() {
        let log = Mutex::new(Vec::new());
        let (a, b, c) = (
            Fake::new("a", &log),
            Fake::new("b", &log),
            Fake::new("c", &log),
        );
        let spacing = Duration::from_millis(60);
        let mut round = Round::new(|| true, spacing);

        let started = std::time::Instant::now();
        assert!(round.update(&a).await);
        assert!(started.elapsed() < spacing);
        b.ready.store(false, Ordering::SeqCst);
        assert!(!round.update(&b).await);
        assert!(started.elapsed() < spacing);
        assert!(round.update(&c).await);
        assert!(started.elapsed() >= spacing);
    }

    /// The library's clock, moving with tokio's paused one, and off by `skew`.
    #[derive(Clone)]
    struct Wall {
        from: tokio::time::Instant,
        skew: Arc<AtomicI64>,
    }

    impl WallClock for Wall {
        fn wall_ms(&self) -> u64 {
            let ran = u64::try_from(self.from.elapsed().as_millis()).unwrap();
            (START_MS + ran).saturating_add_signed(self.skew.load(Ordering::SeqCst))
        }
    }

    /// A library and the times at which rounds ran, on one clock.
    struct World {
        path: PathBuf,
        library: Library,
        wall: Wall,
        rounds: Mutex<Vec<Duration>>,
        enabled: AtomicBool,
    }

    impl World {
        fn new() -> Self {
            let wall = Wall {
                from: tokio::time::Instant::now(),
                skew: Arc::default(),
            };
            let path = tempfile::tempdir().unwrap().keep().join("lumen.db");
            Self {
                library: Library::open(&path, wall.clone()).unwrap(),
                path,
                wall,
                rounds: Mutex::default(),
                enabled: AtomicBool::new(true),
            }
        }

        /// One launch of Lumen, open for as long as `user` takes.
        async fn launch(&self, user: impl AsyncFnOnce(&Activity)) {
            let activity = Activity::default();
            let rounds = keep_up(
                &self.library,
                &activity,
                || self.enabled.load(Ordering::SeqCst),
                || 0,
                || {
                    // Kept before anything is asked, so a crash cannot repeat it.
                    let kept = self.library.setting(LAST_ROUND).unwrap();
                    assert_eq!(kept, Some(self.wall.wall_ms().to_string()));
                    self.rounds.lock().unwrap().push(self.wall.from.elapsed());
                    async {}
                },
            );
            tokio::select! {
                () = rounds => unreachable!("the rounds never end"),
                () = user(&activity) => {}
            }
        }

        fn rounds(&self) -> Vec<Duration> {
            self.rounds.lock().unwrap().clone()
        }

        fn set_clock(&self, skew_ms: i64) {
            self.wall.skew.store(skew_ms, Ordering::SeqCst);
        }
    }

    const MINUTE: Duration = Duration::from_secs(60);
    const HOUR: Duration = Duration::from_secs(60 * 60);
    const DAY_MS: i64 = 24 * 60 * 60 * 1000;

    async fn pass(time: Duration) {
        tokio::time::sleep(time).await;
    }

    /// Three hours of songs, then nobody: what a song change and a click say.
    async fn listen_for_three_hours(activity: &Activity) {
        for _ in 0..45 {
            activity.playing(true);
            pass(4 * MINUTE).await;
        }
        activity.playing(false);
    }

    #[test]
    fn a_round_is_due_three_hours_after_the_last_and_the_random_part_only_adds() {
        let now = 100 * DAY_MS.unsigned_abs();
        let ago = |time: Duration| Some(now - u64::try_from(time.as_millis()).unwrap());

        assert_eq!(turn(now, None, true, 0), Turn::Run);
        assert_eq!(turn(now, ago(HOUR), true, 0), Turn::Wait(2 * HOUR));
        assert_eq!(turn(now, ago(EVERY), true, 0), Turn::Run);
        for random in [0, 1, 12_345_678, u64::MAX] {
            assert!(interval(random) >= EVERY);
            assert!(interval(random) <= EVERY + SPREAD);
        }
        let most = u64::try_from(SPREAD.as_millis()).unwrap();
        assert_eq!(interval(most), EVERY + SPREAD);
        assert_eq!(turn(now, ago(EVERY), true, most), Turn::Wait(SPREAD));
    }

    #[test]
    fn a_round_is_left_out_while_unused_and_a_clock_set_back_is_noticed() {
        let now = 100 * DAY_MS.unsigned_abs();

        assert_eq!(turn(now, None, false, 0), Turn::Unused);
        assert_eq!(turn(now, Some(1), false, 0), Turn::Unused);
        assert_eq!(turn(now, Some(now + 1), true, 0), Turn::ClockSetBack);
    }

    #[test]
    fn what_the_ui_asks_by_itself_is_not_use() {
        for command in ["get_home", "get_player_state", "is_window_maximized"] {
            assert!(!is_user_action(command), "{command}");
        }
        assert!(!is_user_action("take_backup_problem"));
        for command in ["navigate", "submit_search", "toggle_play", "like_track"] {
            assert!(is_user_action(command), "{command}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn three_hours_of_use_and_a_day_in_the_tray_are_two_rounds() {
        let world = World::new();

        world
            .launch(async |activity| {
                listen_for_three_hours(activity).await;
                pass(21 * HOUR).await;
            })
            .await;

        let rounds = world.rounds();
        assert_eq!(rounds.len(), 2, "{rounds:?}");
        assert_eq!(rounds[0], START_DELAY);
        assert!(rounds[1] >= rounds[0] + EVERY);
    }

    #[tokio::test(start_paused = true)]
    async fn five_starts_in_an_hour_are_one_round() {
        let world = World::new();

        for _ in 0..5 {
            world.launch(async |_| pass(12 * MINUTE).await).await;
        }

        assert_eq!(world.rounds(), [START_DELAY]);
    }

    #[tokio::test(start_paused = true)]
    async fn use_after_a_long_absence_brings_one_round_after_the_start_delay() {
        let world = World::new();

        world
            .launch(async |activity| {
                pass(48 * HOUR).await;
                assert_eq!(world.rounds().len(), 1);
                activity.command("get_home");
                pass(HOUR).await;
                assert_eq!(world.rounds().len(), 1);

                let clicked = world.wall.from.elapsed();
                activity.command("navigate");
                pass(START_DELAY + Duration::from_secs(1)).await;
                assert_eq!(world.rounds()[1..], [clicked + START_DELAY]);
                pass(48 * HOUR).await;
            })
            .await;

        assert_eq!(world.rounds().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_that_is_still_playing_counts_though_nothing_else_happens() {
        let world = World::new();

        world
            .launch(async |activity| {
                activity.playing(true);
                pass(10 * HOUR).await;
                assert_eq!(world.rounds().len(), 4);
                // It was playing after the last round, so one more is due.
                activity.playing(false);
                pass(24 * HOUR).await;
            })
            .await;

        assert_eq!(world.rounds().len(), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn a_clock_set_back_starts_no_round_early_and_does_not_stop_them() {
        let world = World::new();
        world.launch(async |_| pass(MINUTE).await).await;
        world.set_clock(-DAY_MS);
        let restarted = world.wall.from.elapsed();

        world.launch(async |_| pass(4 * HOUR).await).await;

        let rounds = world.rounds();
        assert_eq!(rounds.len(), 2, "{rounds:?}");
        assert!(rounds[1] >= restarted + EVERY);
    }

    #[tokio::test(start_paused = true)]
    async fn a_clock_set_forward_brings_no_extra_round() {
        let world = World::new();

        world
            .launch(async |activity| {
                pass(MINUTE).await;
                activity.command("navigate");
                world.set_clock(2 * DAY_MS);
                pass(2 * HOUR).await;
                assert_eq!(world.rounds().len(), 1);
                pass(2 * HOUR).await;
            })
            .await;

        assert_eq!(world.rounds().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_kept_while_the_switch_is_off() {
        let world = World::new();
        world.enabled.store(false, Ordering::SeqCst);

        world
            .launch(async |_| {
                pass(HOUR).await;
                assert_eq!(world.library.setting(LAST_ROUND).unwrap(), None);
                world.enabled.store(true, Ordering::SeqCst);
                pass(3 * HOUR).await;
            })
            .await;

        assert_eq!(world.rounds().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_time_that_cannot_be_kept_starts_no_round_until_it_can() {
        let world = World::new();
        let sql = |sql: &str| {
            let library = Connection::open(&world.path).unwrap();
            library.execute_batch(sql).unwrap();
        };
        sql("CREATE TRIGGER refuse BEFORE INSERT ON settings
             BEGIN SELECT RAISE(ABORT, 'refused'); END");

        world
            .launch(async |_| {
                pass(4 * HOUR).await;
                assert!(world.rounds().is_empty());
                sql("DROP TRIGGER refuse");
                pass(3 * HOUR).await;
            })
            .await;

        assert_eq!(world.rounds().len(), 1);
    }
}
