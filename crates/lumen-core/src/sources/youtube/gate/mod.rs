//! The one limiter every request to a service passes (PROJECT.md 3c): one run at
//! a time, spaced apart, and none while cooling down or paused. Each service has
//! a gate of its own.

mod clock;
mod lane;
mod policy;
mod state_file;

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;

pub use clock::GateClock;
pub use clock::SystemClock;
#[cfg(any(test, feature = "test-support"))]
pub use clock::fake::FakeClock;
pub use lane::{Lane, in_background, inherit};
use policy::GateState;
pub use policy::{GateView, PauseReason, Verdict};
use state_file::StateFile;
#[cfg(any(test, feature = "test-support"))]
pub use state_file::fake::TempDir;

/// What a run does, which decides its spacing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Api,
    YtDlp,
}

/// Requests of one sequence, such as the two that give a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chain(u64);

/// A run's place in a [`Chain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// Spaced as any run; one that follows may come close behind it.
    Leads(Chain),
    /// Needs only [`FOLLOW_GAP`] if the run that ended last is of its chain.
    Follows(Chain),
}

impl Link {
    fn chain(self) -> Chain {
        match self {
            Self::Leads(chain) | Self::Follows(chain) => chain,
        }
    }
}

/// Why a run did not happen.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum GateError {
    #[error("the music service asked Lumen to slow down: cooling down")]
    CoolingDown,
    #[error("requests to the music service are paused")]
    Paused,
    #[error("the request is no longer wanted")]
    Superseded,
}

/// The cool-down at which a job that goes on by itself after each one stops
/// instead, counted over one run of it.
pub const UNATTENDED_COOL_DOWNS: u32 = 3;
const SPACING: Duration = Duration::from_secs(1);
/// Between two yt-dlp runs. One the user waits for may come [`SPACING`] after a
/// background one; what it saves is added to the wait of the next background
/// run, so there are no more runs over time.
const YT_DLP_SPACING: Duration = Duration::from_secs(5);
/// Between a request and the one that follows from its answer at once.
pub const FOLLOW_GAP: Duration = Duration::from_millis(150);
/// The longest single wait for a cool-down to end, so a suspended PC or a
/// changed clock is noticed soon.
const NAP: Duration = Duration::from_secs(60);

pub struct Gate<C> {
    clock: C,
    file: StateFile,
    /// Held for a whole run. Tokio's lock serves callers in order.
    turn: tokio::sync::Mutex<Ends>,
    /// Held for a whole background run, so that they keep their order while
    /// only the first of them stands aside for the others.
    line: tokio::sync::Mutex<()>,
    /// How many interactive runs wait or are under way.
    urgent: watch::Sender<usize>,
    /// Numbers the chains.
    chains: AtomicU64,
    /// Held briefly, so status and Resume never wait behind a request.
    state: std::sync::Mutex<GateState>,
}

/// When earlier runs ended, in monotonic time.
#[derive(Default)]
struct Ends {
    any: Option<Duration>,
    yt_dlp: Option<YtDlpEnd>,
    /// How much of the yt-dlp spacing was taken early and not yet given back.
    owed: Duration,
    /// The chain of the run that ended last.
    chain: Option<Chain>,
}

/// How the last yt-dlp run ended.
#[derive(Clone, Copy)]
struct YtDlpEnd {
    at: Duration,
    /// Whether nobody was waiting for it.
    background: bool,
}

impl Ends {
    /// The earliest time a run of `kind` may start. `background` says that
    /// nobody waits for it.
    fn earliest(&self, kind: Kind, link: Option<Link>, background: bool) -> Duration {
        let follows = matches!(link, Some(Link::Follows(chain)) if self.chain == Some(chain));
        let spacing = if follows { FOLLOW_GAP } else { SPACING };
        let after_any = self.any.map(|end| end + spacing);
        let after_yt_dlp = self.yt_dlp.filter(|_| kind == Kind::YtDlp).map(|end| {
            let spacing = match (background, end.background) {
                (true, _) => YT_DLP_SPACING + self.owed,
                (false, true) => SPACING,
                (false, false) => YT_DLP_SPACING,
            };
            end.at + spacing
        });
        after_any.max(after_yt_dlp).unwrap_or_default()
    }

    /// Settles what is owed as a yt-dlp run starts at `now`: a run that comes
    /// early adds to it, and time beyond the spacing pays it off.
    fn settle(&mut self, now: Duration) {
        if let Some(end) = self.yt_dlp {
            let gap = now.saturating_sub(end.at);
            self.owed = (self.owed + YT_DLP_SPACING).saturating_sub(gap);
        }
    }
}

/// One interactive run, waiting or under way.
struct Claim<'a>(&'a watch::Sender<usize>);

impl<'a> Claim<'a> {
    fn new(urgent: &'a watch::Sender<usize>) -> Self {
        urgent.send_modify(|runs| *runs += 1);
        Self(urgent)
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|runs| *runs -= 1);
    }
}

/// Records the end of a run, also when its future is dropped halfway: the
/// request may already be out.
struct Running<'a, C: GateClock> {
    ends: &'a mut Ends,
    clock: &'a C,
    kind: Kind,
    link: Option<Link>,
    lane: Option<&'a Lane>,
}

impl<C: GateClock> Drop for Running<'_, C> {
    fn drop(&mut self) {
        let now = self.clock.monotonic();
        self.ends.any = Some(now);
        self.ends.chain = self.link.map(Link::chain);
        if self.kind == Kind::YtDlp {
            self.ends.yt_dlp = Some(YtDlpEnd {
                at: now,
                // The user may have come to wait for it on the way.
                background: self.lane.is_some_and(|lane| !lane.urgent()),
            });
        }
    }
}

impl<C: GateClock> Gate<C> {
    /// Takes up the state saved at `path`.
    pub fn new(clock: C, path: PathBuf) -> Self {
        let file = StateFile::new(path);
        let state = file.load();
        Self {
            clock,
            file,
            turn: Default::default(),
            line: Default::default(),
            urgent: watch::Sender::new(0),
            chains: AtomicU64::new(0),
            state: std::sync::Mutex::new(state),
        }
    }

    /// Waits for its turn, then runs `work` and applies its verdict. A blocked
    /// gate refuses at once; spacing only waits. `wanted` is asked again after
    /// waiting. Under a background [`Lane`], every interactive run that waits
    /// goes first.
    pub async fn run<T, Fut>(
        &self,
        kind: Kind,
        wanted: impl Fn() -> bool,
        work: impl FnOnce() -> Fut,
    ) -> Result<T, GateError>
    where
        Fut: Future<Output = (Verdict, T)>,
    {
        self.run_linked(kind, None, wanted, work).await
    }

    /// A new chain, for [`Self::run_linked`].
    pub fn chain(&self) -> Chain {
        Chain(self.chains.fetch_add(1, Ordering::Relaxed))
    }

    /// As [`Self::run`], for a run that is part of a chain.
    pub async fn run_linked<T, Fut>(
        &self,
        kind: Kind,
        link: Option<Link>,
        wanted: impl Fn() -> bool,
        work: impl FnOnce() -> Fut,
    ) -> Result<T, GateError>
    where
        Fut: Future<Output = (Verdict, T)>,
    {
        self.check()?;
        let still_wanted = || {
            self.check()?;
            wanted().then_some(()).ok_or(GateError::Superseded)
        };
        let lane = lane::current();
        let waiting = lane.as_ref().filter(|lane| !lane.urgent());
        let _line = match waiting {
            Some(lane) => tokio::select! {
                line = self.line.lock() => Some(line),
                () = lane.promoted() => None,
            },
            None => None,
        };
        // Given up after the turn, when the run is over.
        let mut claim = None;
        let mut ends = loop {
            let background = lane.as_ref().filter(|lane| !lane.urgent());
            let mut others = self.urgent.subscribe();
            if let Some(lane) = background {
                tokio::select! {
                    // Fails only without a sender, which the gate holds.
                    _ = others.wait_for(|runs| *runs == 0) => {}
                    () = lane.promoted() => continue,
                }
            } else {
                claim.get_or_insert_with(|| Claim::new(&self.urgent));
            }
            let ends = self.turn.lock().await;
            let background = lane.as_ref().filter(|lane| !lane.urgent());
            if background.is_some() && *self.urgent.borrow() > 0 {
                continue;
            }
            still_wanted()?;
            let wait = ends
                .earliest(kind, link, background.is_some())
                .saturating_sub(self.clock.monotonic());
            if wait.is_zero() {
                break ends;
            }
            match background {
                // Nothing has been sent, so the turn can still be given up.
                Some(lane) => tokio::select! {
                    biased;
                    _ = others.wait_for(|runs| *runs > 0) => continue,
                    () = lane.promoted() => continue,
                    () = self.clock.sleep(wait) => {}
                },
                None => self.clock.sleep(wait).await,
            }
            still_wanted()?;
            break ends;
        };
        if kind == Kind::YtDlp {
            ends.settle(self.clock.monotonic());
        }
        let running = Running {
            ends: &mut ends,
            clock: &self.clock,
            kind,
            link,
            lane: lane.as_ref(),
        };
        let (verdict, output) = work().await;
        drop(running);
        // Applied before the turn is given up, so the next caller sees it.
        self.apply(&verdict);
        Ok(output)
    }

    /// The clock the gate runs on, as Unix milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.clock.wall_ms()
    }

    /// Waits `base` and up to `spread` more, at random, without taking a turn,
    /// so that anything else may go in between.
    pub async fn rest(&self, base: Duration, spread: Duration) {
        let limit = u64::try_from(spread.as_micros()).unwrap_or(u64::MAX);
        let extra = Duration::from_micros(self.clock.jitter() % limit.max(1));
        self.clock.sleep(base + extra).await;
    }

    /// Sleeps towards `until_ms`, for [`NAP`] at most.
    pub async fn nap_until(&self, until_ms: u64) {
        let left = Duration::from_millis(until_ms.saturating_sub(self.now_ms()));
        self.clock.sleep(left.min(NAP)).await;
    }

    /// The clock's time since a fixed point, which no clock change moves.
    pub fn monotonic(&self) -> Duration {
        self.clock.monotonic()
    }

    pub fn view(&self) -> GateView {
        self.lock().view(self.clock.wall_ms())
    }

    /// Ends a pause, if that can be saved. Sends nothing.
    pub fn resume(&self) {
        let mut state = self.lock();
        let mut resumed = state.clone();
        resumed.resume();
        match self.file.save(&resumed) {
            Ok(()) => *state = resumed,
            Err(_) => state.paused = Some(PauseReason::StateUnwritable),
        }
    }

    /// Counts a failure that no run of the gate's saw.
    pub fn count_failure(&self) {
        self.apply(&Verdict::Failure);
    }

    pub fn pause(&self, reason: PauseReason) {
        self.change(|state| state.pause(reason));
    }

    /// Counts one outcome.
    pub(super) fn apply(&self, verdict: &Verdict) {
        let (now, jitter) = (self.clock.wall_ms(), self.clock.jitter());
        self.change(|state| state.apply(verdict, now, jitter));
    }

    /// Saves every change. A change that cannot be saved would be lost in a
    /// restart, so it pauses.
    fn change(&self, change: impl FnOnce(&mut GateState)) {
        let mut state = self.lock();
        let before = state.clone();
        change(&mut state);
        if *state != before && self.file.save(&state).is_err() {
            state.paused = Some(PauseReason::StateUnwritable);
        }
    }

    fn check(&self) -> Result<(), GateError> {
        match self.view() {
            GateView::Ready => Ok(()),
            GateView::CoolingDown { .. } => Err(GateError::CoolingDown),
            GateView::Paused { .. } => Err(GateError::Paused),
        }
    }

    /// A panic elsewhere must not lock the gate for good.
    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use tokio::sync::oneshot;
    use tokio::task::{JoinHandle, yield_now};

    use super::*;

    const NOW: u64 = 1_700_000_000_000;
    const SECOND: Duration = Duration::from_secs(1);

    struct Fixture {
        dir: TempDir,
        clock: FakeClock,
        gate: Arc<Gate<FakeClock>>,
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new();
        let clock = FakeClock::at(NOW);
        let gate = Arc::new(Gate::new(clock.clone(), path(&dir)));
        Fixture { dir, clock, gate }
    }

    fn path(dir: &TempDir) -> PathBuf {
        dir.path().join("youtube-gate.json")
    }

    async fn run(gate: &Gate<FakeClock>, kind: Kind, verdict: Verdict) -> Result<(), GateError> {
        gate.run(kind, || true, || async { (verdict, ()) }).await
    }

    /// Lets spawned tasks run as far as they can.
    async fn settle() {
        for _ in 0..10 {
            yield_now().await;
        }
    }

    /// A run that records its name and, if given, waits to be let go.
    fn spawn(
        gate: &Arc<Gate<FakeClock>>,
        log: &Arc<Mutex<Vec<&'static str>>>,
        name: &'static str,
        hold: Option<oneshot::Receiver<Verdict>>,
    ) -> JoinHandle<Result<(), GateError>> {
        let (gate, log) = (gate.clone(), log.clone());
        tokio::spawn(async move {
            gate.run(
                Kind::Api,
                || true,
                || async move {
                    log.lock().unwrap().push(name);
                    let verdict = match hold {
                        Some(hold) => hold.await.unwrap(),
                        None => Verdict::Success,
                    };
                    (verdict, ())
                },
            )
            .await
        })
    }

    #[test]
    fn a_refusal_names_no_service_since_every_gate_uses_it() {
        for refusal in [
            GateError::CoolingDown,
            GateError::Paused,
            GateError::Superseded,
        ] {
            let text = refusal.to_string();
            assert!(!text.contains("YouTube"), "{text}");
        }
    }

    #[tokio::test]
    async fn one_run_at_a_time_in_the_order_they_came() {
        let f = fixture();
        let log = Arc::default();
        let (release, hold) = oneshot::channel();
        let first = spawn(&f.gate, &log, "first", Some(hold));
        settle().await;
        let others = ["second", "third", "fourth"].map(|name| spawn(&f.gate, &log, name, None));
        settle().await;
        assert_eq!(*log.lock().unwrap(), ["first"]);

        release.send(Verdict::Success).unwrap();

        assert_eq!(first.await.unwrap(), Ok(()));
        for other in others {
            assert_eq!(other.await.unwrap(), Ok(()));
        }
        assert_eq!(*log.lock().unwrap(), ["first", "second", "third", "fourth"]);
    }

    #[tokio::test]
    async fn api_runs_are_a_second_apart_counted_from_the_previous_end() {
        let f = fixture();
        let clock = f.clock.clone();
        f.gate
            .run(
                Kind::Api,
                || true,
                || async move {
                    clock.advance(10 * SECOND);
                    (Verdict::Success, ())
                },
            )
            .await
            .unwrap();

        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();
        f.clock.advance(Duration::from_millis(400));
        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();
        f.clock.advance(2 * SECOND);
        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();

        assert_eq!(f.clock.slept(), [SECOND, Duration::from_millis(600)]);
    }

    #[tokio::test]
    async fn yt_dlp_runs_are_five_seconds_apart() {
        let f = fixture();

        for kind in [Kind::YtDlp, Kind::Api, Kind::YtDlp, Kind::YtDlp] {
            run(&f.gate, kind, Verdict::Success).await.unwrap();
        }

        assert_eq!(f.clock.slept(), [SECOND, 4 * SECOND, 5 * SECOND]);
    }

    #[tokio::test]
    async fn a_dropped_run_still_spaces_the_next_one() {
        let f = fixture();
        let log = Arc::default();
        let (_release, hold) = oneshot::channel();
        let dropped = spawn(&f.gate, &log, "dropped", Some(hold));
        settle().await;
        dropped.abort();
        assert!(dropped.await.is_err());

        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();

        assert_eq!(f.clock.slept(), [SECOND]);
    }

    #[tokio::test]
    async fn a_blocked_gate_runs_nothing_for_new_or_queued_callers() {
        for (verdict, refusal) in [
            (Verdict::BotCheck, GateError::Paused),
            (
                Verdict::RateLimited { retry_after: None },
                GateError::CoolingDown,
            ),
        ] {
            let f = fixture();
            let log = Arc::default();
            let (release, hold) = oneshot::channel();
            let first = spawn(&f.gate, &log, "first", Some(hold));
            settle().await;
            let queued = spawn(&f.gate, &log, "queued", None);
            settle().await;

            release.send(verdict).unwrap();

            assert_eq!(first.await.unwrap(), Ok(()));
            assert_eq!(queued.await.unwrap(), Err(refusal));
            assert_eq!(
                spawn(&f.gate, &log, "new", None).await.unwrap(),
                Err(refusal)
            );
            assert_eq!(*log.lock().unwrap(), ["first"]);
            assert!(f.clock.slept().is_empty());
        }
    }

    #[tokio::test]
    async fn an_unwanted_caller_sends_nothing_and_delays_nobody() {
        let f = fixture();
        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();
        let (asked, sent) = (AtomicUsize::new(0), AtomicUsize::new(0));

        // Wanted when its turn comes, not after the spacing wait.
        let skipped = f
            .gate
            .run(
                Kind::Api,
                || asked.fetch_add(1, Ordering::SeqCst) == 0,
                || async { (Verdict::Failure, sent.fetch_add(1, Ordering::SeqCst)) },
            )
            .await;
        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();

        assert_eq!(skipped, Err(GateError::Superseded));
        assert_eq!(sent.load(Ordering::SeqCst), 0);
        assert_eq!(f.clock.slept(), [SECOND]);
    }

    #[tokio::test]
    async fn blocks_survive_a_restart_and_resume_is_saved() {
        let f = fixture();
        run(&f.gate, Kind::Api, Verdict::BotCheck).await.unwrap();
        let restart = || Gate::new(f.clock.clone(), path(&f.dir));
        let paused = GateView::Paused {
            reason: PauseReason::BotCheck,
        };
        assert_eq!(restart().view(), paused);

        restart().resume();

        let cooling = GateView::CoolingDown {
            until_ms: NOW + 60_000,
        };
        assert_eq!(restart().view(), cooling);
        assert_eq!(
            run(&restart(), Kind::Api, Verdict::Success).await,
            Err(GateError::CoolingDown)
        );
    }

    #[tokio::test]
    async fn an_hour_limit_is_saved_before_the_next_run_and_survives_a_restart() {
        let f = fixture();
        let limited = Verdict::HourLimited { retry_after: None };
        run(&f.gate, Kind::YtDlp, limited).await.unwrap();
        let cooling = GateView::CoolingDown {
            until_ms: NOW + 3_600_000,
        };

        let restarted = Gate::new(f.clock.clone(), path(&f.dir));

        assert_eq!(restarted.view(), cooling);
        assert_eq!(f.gate.view(), cooling);
        for gate in [&*f.gate, &restarted] {
            assert_eq!(
                run(gate, Kind::Api, Verdict::Success).await,
                Err(GateError::CoolingDown)
            );
        }
    }

    #[tokio::test]
    async fn the_step_fades_by_the_hour_also_across_a_restart() {
        let f = fixture();
        let limited = || Verdict::RateLimited { retry_after: None };
        // Three limits, each waited out and followed by a success.
        for wait in [60, 120, 240] {
            run(&f.gate, Kind::Api, limited()).await.unwrap();
            f.clock.advance(wait * SECOND);
            run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();
        }
        f.clock.advance(2 * 3_600 * SECOND);
        let restarted = Gate::new(f.clock.clone(), path(&f.dir));

        run(&restarted, Kind::Api, limited()).await.unwrap();

        let until_ms = restarted.now_ms() + 120_000;
        assert_eq!(restarted.view(), GateView::CoolingDown { until_ms });
    }

    #[tokio::test]
    async fn a_failed_save_pauses_until_a_resume_can_be_saved() {
        let f = fixture();
        // A folder where the file belongs makes every save fail.
        std::fs::create_dir_all(path(&f.dir).join("in-the-way")).unwrap();

        run(&f.gate, Kind::Api, Verdict::Failure).await.unwrap();

        let unwritable = GateView::Paused {
            reason: PauseReason::StateUnwritable,
        };
        assert_eq!(f.gate.view(), unwritable);
        f.gate.resume();
        assert_eq!(f.gate.view(), unwritable);
        std::fs::remove_dir_all(path(&f.dir)).unwrap();
        f.gate.resume();
        assert_eq!(f.gate.view(), GateView::Ready);
    }

    /// As [`spawn`], behind everything interactive.
    fn spawn_in(
        lane: Lane,
        gate: &Arc<Gate<FakeClock>>,
        log: &Arc<Mutex<Vec<&'static str>>>,
        name: &'static str,
    ) -> JoinHandle<Result<(), GateError>> {
        let (gate, log) = (gate.clone(), log.clone());
        tokio::spawn(lane.hold(async move {
            gate.run(
                Kind::Api,
                || true,
                || async move {
                    log.lock().unwrap().push(name);
                    (Verdict::Success, ())
                },
            )
            .await
        }))
    }

    #[tokio::test]
    async fn what_the_user_waits_for_goes_ahead_of_queued_background_work() {
        let f = fixture();
        let log = Arc::default();
        let (release, hold) = oneshot::channel();
        let first = spawn(&f.gate, &log, "first", Some(hold));
        settle().await;
        let queued =
            ["import", "matching"].map(|name| spawn_in(Lane::background(), &f.gate, &log, name));
        settle().await;
        let play = spawn(&f.gate, &log, "play", None);
        settle().await;

        release.send(Verdict::Success).unwrap();

        for run in [first, play].into_iter().chain(queued) {
            assert_eq!(run.await.unwrap(), Ok(()));
        }
        assert_eq!(
            *log.lock().unwrap(),
            ["first", "play", "import", "matching"]
        );
    }

    #[tokio::test]
    async fn background_work_gives_up_its_turn_while_it_waits_out_the_spacing() {
        let f = fixture();
        let log = Arc::default();
        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();
        let release = f.clock.hold_next_sleep();
        let import = spawn_in(Lane::background(), &f.gate, &log, "import");
        settle().await;

        let play = spawn(&f.gate, &log, "play", None);

        assert_eq!(play.await.unwrap(), Ok(()));
        assert_eq!(import.await.unwrap(), Ok(()));
        assert_eq!(*log.lock().unwrap(), ["play", "import"]);
        // Each still a full second after the run before it.
        assert_eq!(f.clock.slept(), [SECOND; 3]);
        drop(release);
    }

    #[tokio::test]
    async fn work_the_user_comes_to_wait_for_moves_up() {
        let f = fixture();
        let log = Arc::default();
        let (release, hold) = oneshot::channel();
        let first = spawn(&f.gate, &log, "first", Some(hold));
        settle().await;
        let import = spawn_in(Lane::background(), &f.gate, &log, "import");
        settle().await;
        let lane = Lane::background();
        let ahead = spawn_in(lane.clone(), &f.gate, &log, "ahead");
        settle().await;

        lane.promote();
        settle().await;
        release.send(Verdict::Success).unwrap();

        for run in [first, import, ahead] {
            assert_eq!(run.await.unwrap(), Ok(()));
        }
        assert_eq!(*log.lock().unwrap(), ["first", "ahead", "import"]);
    }

    #[tokio::test]
    async fn a_run_that_follows_its_lead_waits_only_the_gap() {
        let f = fixture();
        let chain = f.gate.chain();
        let linked = |link| {
            f.gate.run_linked(
                Kind::Api,
                Some(link),
                || true,
                || async { (Verdict::Success, ()) },
            )
        };

        linked(Link::Leads(chain)).await.unwrap();
        linked(Link::Follows(chain)).await.unwrap();
        // Another run came between: the usual spacing.
        run(&f.gate, Kind::Api, Verdict::Success).await.unwrap();
        linked(Link::Follows(chain)).await.unwrap();

        assert_eq!(f.clock.slept(), [FOLLOW_GAP, SECOND, SECOND]);
    }

    /// A yt-dlp run that nobody waits for, as a resolve ahead is.
    async fn run_behind(gate: &Gate<FakeClock>) {
        lane::in_background(run(gate, Kind::YtDlp, Verdict::Success))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_song_the_user_waits_for_starts_soon_after_a_background_yt_dlp_run() {
        let f = fixture();

        run_behind(&f.gate).await;
        run(&f.gate, Kind::YtDlp, Verdict::Success).await.unwrap();

        assert_eq!(f.clock.slept(), [SECOND]);
    }

    #[tokio::test]
    async fn a_pick_that_ends_a_background_yt_dlp_run_starts_soon_after_it() {
        let f = fixture();
        let gate = Arc::clone(&f.gate);
        let ahead = tokio::spawn(lane::in_background(async move {
            gate.run(
                Kind::YtDlp,
                || true,
                || async {
                    std::future::pending::<()>().await;
                    (Verdict::Success, ())
                },
            )
            .await
        }));
        settle().await;
        ahead.abort();
        assert!(ahead.await.is_err());

        run(&f.gate, Kind::YtDlp, Verdict::Success).await.unwrap();

        assert_eq!(f.clock.slept(), [SECOND]);
    }

    #[tokio::test]
    async fn picks_in_a_row_stay_five_seconds_apart() {
        let f = fixture();

        run_behind(&f.gate).await;
        for _ in 0..3 {
            run(&f.gate, Kind::YtDlp, Verdict::Success).await.unwrap();
        }

        assert_eq!(f.clock.slept(), [SECOND, 5 * SECOND, 5 * SECOND]);
    }

    #[tokio::test]
    async fn background_yt_dlp_runs_give_back_the_time_a_pick_took() {
        let f = fixture();

        for _ in 0..3 {
            run_behind(&f.gate).await;
            run(&f.gate, Kind::YtDlp, Verdict::Success).await.unwrap();
        }
        run_behind(&f.gate).await;

        // Two runs take ten seconds of spacing, as they always did.
        let (pick, behind) = (SECOND, 9 * SECOND);
        assert_eq!(f.clock.slept(), [pick, behind, pick, behind, pick, behind]);
    }

    #[tokio::test]
    async fn time_that_passes_pays_back_what_a_pick_took() {
        let f = fixture();
        run_behind(&f.gate).await;
        run(&f.gate, Kind::YtDlp, Verdict::Success).await.unwrap();
        // Two seconds more than the spacing: two of the four owed are paid.
        f.clock.advance(7 * SECOND);
        run(&f.gate, Kind::YtDlp, Verdict::Success).await.unwrap();

        run_behind(&f.gate).await;

        assert_eq!(f.clock.slept(), [SECOND, 7 * SECOND]);
    }

    #[tokio::test]
    async fn a_background_run_the_user_came_to_wait_for_counts_as_a_pick() {
        let f = fixture();
        let lane = Lane::background();
        let promote = lane.clone();
        lane.hold(f.gate.run(
            Kind::YtDlp,
            || true,
            || async move {
                promote.promote();
                (Verdict::Success, ())
            },
        ))
        .await
        .unwrap();

        run(&f.gate, Kind::YtDlp, Verdict::Success).await.unwrap();

        assert_eq!(f.clock.slept(), [5 * SECOND]);
    }
}
