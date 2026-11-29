//! The test sequence. Every wait goes through `tick`, so ads are recorded and a
//! stop is acted on wherever the run is.

use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::anyhow;
use serde_json::json;
use tauri::{Emitter, Url, WebviewWindow};
use tokio::{sync::mpsc, time::sleep};

use crate::{
    gate::{Ledger, Limits, StopReason},
    probe::{Now, Probe, kbps},
    report::{Ad, PauseResume, Report, Seek, Start, Track},
    safety::{self, Seen},
    webview,
};

const TICK: Duration = Duration::from_millis(500);
const FAST: Duration = Duration::from_millis(200);
/// Longest wait through ads or an unrecognised player before giving up.
const AD_LIMIT: Duration = Duration::from_secs(360);

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub enum Halt {
    /// An account-safety stop. It is saved and blocks later runs.
    Safety(StopReason),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Halt {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(error)
    }
}

type Step<T> = Result<T, Halt>;

fn failed<T>(why: &str) -> Step<T> {
    Err(Halt::Failed(anyhow!("{why}")))
}

#[derive(Clone, Copy, PartialEq)]
enum Ending {
    Natural,
    BeforeEnd,
}

/// Asks the script to measure RAM by leaving a file, and optionally waits for
/// its answer.
pub struct Signals(pub PathBuf);

impl Signals {
    pub async fn measure(&self, name: &str, wait: bool) {
        let _ = std::fs::write(self.0.join(format!("phase-{name}")), "");
        let ack = self.0.join(format!("ack-{name}"));
        let since = Instant::now();
        while wait && !ack.exists() && since.elapsed() < Duration::from_secs(150) {
            sleep(Duration::from_secs(1)).await;
        }
    }
}

pub struct Run {
    window: WebviewWindow,
    seen: mpsc::UnboundedReceiver<Seen>,
    ledger: Ledger,
    ledger_path: PathBuf,
    limits: Limits,
    pub report: Report,
    report_path: PathBuf,
    signals: Signals,
    fake: bool,
    began: Instant,
    last_tick: Instant,
    last_state: (Now, Option<String>, bool),
    /// The ad now playing: its place in the report and when it began.
    ad: Option<(usize, Instant)>,
    starts: usize,
    silent_ticks: u32,
    logged_out_ticks: u32,
    login_page_since: Option<Instant>,
    media_error_noted: bool,
}

impl Run {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: WebviewWindow,
        seen: mpsc::UnboundedReceiver<Seen>,
        ledger: Ledger,
        ledger_path: PathBuf,
        limits: Limits,
        report: Report,
        report_path: PathBuf,
        signals: Signals,
        fake: bool,
    ) -> Self {
        Self {
            window,
            seen,
            ledger,
            ledger_path,
            limits,
            report,
            report_path,
            signals,
            fake,
            began: Instant::now(),
            last_tick: Instant::now(),
            last_state: (Now::Nothing, None, false),
            ad: None,
            starts: 0,
            silent_ticks: 0,
            logged_out_ticks: 0,
            login_page_since: None,
            media_error_noted: false,
        }
    }

    fn note(&mut self, text: impl Into<String>) {
        let text = format!("{:>5} s  {}", self.began.elapsed().as_secs(), text.into());
        println!("{text}");
        self.report.notes.push(text);
    }

    fn save_ledger(&self) -> Step<()> {
        Ok(self.ledger.save(&self.ledger_path)?)
    }

    fn drain_responses(&mut self) -> Step<()> {
        while let Ok(seen) = self.seen.try_recv() {
            if seen.status >= 400 {
                let key = format!("{} {}", seen.endpoint.name(), seen.status);
                *self.report.http_errors.entry(key).or_default() += 1;
            }
            let mut over = false;
            if seen.licence_request {
                self.report.licence_requests += 1;
                over = self.ledger.record_licence(unix_now(), &self.limits);
                self.save_ledger()?;
                self.note(format!("licence request, HTTP {}", seen.status));
            }
            if let Some(reason) = seen.stop {
                return Err(Halt::Safety(reason));
            }
            if over {
                return Err(Halt::Safety(StopReason::LicenceCeiling));
            }
        }
        Ok(())
    }

    fn check_address(&mut self) -> Step<()> {
        let url = self.window.url().map_err(anyhow::Error::from)?;
        match safety::navigation_stop(&url) {
            Some(reason @ StopReason::Captcha { .. }) => Err(Halt::Safety(reason)),
            // A passing redirect is fine, staying on the login page is not.
            Some(reason) => {
                let since = *self.login_page_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(10) {
                    return Err(Halt::Safety(reason));
                }
                Ok(())
            }
            None => {
                self.login_page_since = None;
                Ok(())
            }
        }
    }

    async fn tick_every(&mut self, interval: Duration) -> Step<Probe> {
        sleep(interval).await;
        self.drain_responses()?;
        self.check_address()?;
        let probe = match webview::call::<Probe>(&self.window, "state()").await {
            Ok(Some(probe)) => {
                self.silent_ticks = 0;
                probe
            }
            _ => {
                self.silent_ticks += 1;
                if self.silent_ticks > 120 {
                    return failed("the page stopped answering");
                }
                Probe::default()
            }
        };
        if probe.challenge {
            return Err(Halt::Safety(StopReason::Captcha {
                detail: "a challenge frame is showing".into(),
            }));
        }
        self.logged_out_ticks = if probe.logged_out {
            self.logged_out_ticks + 1
        } else {
            0
        };
        if self.logged_out_ticks > 10 {
            return Err(Halt::Safety(StopReason::SessionRejected {
                detail: "the player shows the log-in button".into(),
            }));
        }
        let passed = self.last_tick.elapsed().as_secs_f64();
        self.last_tick = Instant::now();
        let now = probe.now();
        if now == Now::Track && probe.playing() {
            self.report.music_secs += passed.min(2.0);
        }
        self.follow_ad(&probe, now);
        if let Some(code) = probe.media.as_ref().and_then(|m| m.error_code)
            && !self.media_error_noted
        {
            self.media_error_noted = true;
            self.note(format!("media element error {code}"));
        }
        let state = (now, probe.track_key(), probe.playing());
        if state != self.last_state {
            let _ = self.window.emit(
                "player-state",
                json!({"now": now, "track": state.1, "title": probe.title,
                       "playing": state.2, "position": probe.position()}),
            );
            self.last_state = state;
        }
        Ok(probe)
    }

    async fn tick(&mut self) -> Step<Probe> {
        self.tick_every(TICK).await
    }

    async fn wait(&mut self, time: Duration) -> Step<Probe> {
        let since = Instant::now();
        loop {
            let probe = self.tick().await?;
            if since.elapsed() >= time {
                return Ok(probe);
            }
        }
    }

    fn follow_ad(&mut self, probe: &Probe, now: Now) {
        if now != Now::Ad {
            if let Some((index, since)) = self.ad.take() {
                self.report.ads[index].lasted_secs = since.elapsed().as_secs_f64().round();
                self.note("ad over");
            }
            return;
        }
        let same = self
            .ad
            .is_some_and(|(index, _)| self.report.ads[index].title == probe.title);
        if !same {
            if let Some((index, since)) = self.ad.take() {
                self.report.ads[index].lasted_secs = since.elapsed().as_secs_f64().round();
            }
            self.report.ads.push(Ad {
                at_run_secs: self.began.elapsed().as_secs(),
                music_secs_before: self.report.music_secs.round(),
                starts_before: self.starts,
                title: probe.title.clone(),
                artist: probe.artist.clone(),
                shown_duration_secs: probe.shown_duration,
                lasted_secs: 0.0,
                played: false,
                signals: probe.ad.clone(),
            });
            self.ad = Some((self.report.ads.len() - 1, Instant::now()));
            self.note("ad started; nothing is pressed until it is over");
        }
        if let Some((index, since)) = self.ad {
            let ad = &mut self.report.ads[index];
            ad.lasted_secs = since.elapsed().as_secs_f64().round();
            ad.played |= probe.playing();
            ad.signals.skip_disabled |= probe.ad.skip_disabled;
            ad.signals.seek_disabled |= probe.ad.seek_disabled;
        }
    }

    /// Waits, without touching anything, until the player shows a song or
    /// nothing.
    async fn wait_ad_free(&mut self) -> Step<Probe> {
        let since = Instant::now();
        loop {
            let probe = self.tick().await?;
            if matches!(probe.now(), Now::Track | Now::Nothing) {
                return Ok(probe);
            }
            if since.elapsed() > AD_LIMIT {
                return failed("the player stayed in an ad or an unrecognised state");
            }
        }
    }

    async fn press(&mut self, call: &str) -> Step<String> {
        Ok(webview::call::<String>(&self.window, call)
            .await?
            .unwrap_or_else(|| "missing".into()))
    }

    /// Pauses a playing song. Returns the time it took.
    async fn pause(&mut self) -> Step<Option<u64>> {
        let probe = self.tick_every(FAST).await?;
        if probe.now() != Now::Track || !probe.playing() {
            return Ok(None);
        }
        if self.press("toggle()").await? != "ok" {
            return Ok(None);
        }
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(5) {
            if !self.tick_every(FAST).await?.playing() {
                return Ok(Some(since.elapsed().as_millis() as u64));
            }
        }
        self.note("pause did not take effect");
        Ok(None)
    }

    /// Holds until the safety limits allow one more track start.
    async fn pace(&mut self, keep_paused: bool) -> Step<()> {
        let mut announced = false;
        loop {
            let secs = self.ledger.wait_before_start(unix_now(), &self.limits);
            if secs == 0 {
                return Ok(());
            }
            if !announced {
                announced = true;
                self.report.pacing_waits_secs.push(secs);
                self.note(format!("pacing: next track start in {secs} s"));
            }
            let probe = self.tick().await?;
            if keep_paused && probe.now() == Now::Track && probe.playing() {
                self.pause().await?;
            }
        }
    }

    fn count_start(&mut self) -> Step<()> {
        self.starts += 1;
        self.ledger.record_start(unix_now());
        self.save_ledger()
    }

    /// After a press that starts a new track: waits for its audio to move.
    async fn await_start(&mut self, wanted: Option<&str>, before: Option<String>) -> Step<Start> {
        let (waited, mut ad_time) = (Instant::now(), Duration::ZERO);
        let mut last_tick = Instant::now();
        let mut ad_first = false;
        let mut clock = None;
        let (mut paused_since, mut resumed) = (None, false);
        loop {
            let probe = self.tick_every(FAST).await?;
            let step = last_tick.elapsed();
            last_tick = Instant::now();
            if probe.now() == Now::Ad {
                ad_first = true;
                ad_time += step;
            }
            let moved = probe.media.as_ref().map(|m| m.current_time);
            let advancing = matches!((clock, moved), (Some(a), Some(b)) if b > a);
            clock = moved;
            let key = probe.track_key();
            let new = key.is_some()
                && (key != before || (wanted.is_some() && probe.track_id.as_deref() == wanted));
            if new && probe.playing() && advancing {
                return Ok(Start {
                    latency_ms: waited.elapsed().saturating_sub(ad_time).as_millis() as u64,
                    ad_first,
                    playing_id: probe.track_id,
                    title: probe.title,
                });
            }
            if waited.elapsed().saturating_sub(ad_time) > Duration::from_secs(45) {
                return failed("the track did not start within 45 s");
            }
            if ad_time > AD_LIMIT {
                return failed("the ad did not end");
            }
            // The page's own start and the press can cross and leave the song
            // paused. One press of the bar's play button, never during an ad.
            if probe.now() == Now::Track && !probe.playing() {
                let since = *paused_since.get_or_insert_with(Instant::now);
                if !resumed && since.elapsed() > Duration::from_secs(5) {
                    resumed = true;
                    let answer = self.press("toggle()").await?;
                    self.note(format!(
                        "the song stayed paused, pressed play once ({answer})"
                    ));
                }
            } else {
                paused_since = None;
            }
        }
    }

    async fn start_track(&mut self, id: &str) -> Step<Start> {
        self.wait_ad_free().await?;
        self.pause().await?;
        self.pace(true).await?;
        let path = format!("/track/{id}");
        let _: Option<String> = webview::call(&self.window, &format!("open('{path}')")).await?;
        let since = Instant::now();
        let mut reloaded = false;
        let before = loop {
            let probe = self.tick().await?;
            // Long enough for a song the page starts by itself to show.
            if since.elapsed() >= Duration::from_secs(4)
                && probe.path.contains(id)
                && probe.play_button
            {
                // The account's last song may already be loaded before the first
                // start, so there is nothing it has to differ from.
                break probe.track_key().filter(|_| self.starts > 0);
            }
            if !reloaded && !self.fake && since.elapsed() > Duration::from_secs(15) {
                reloaded = true;
                self.note("track page not shown, loading it in full");
                let url = Url::parse(webview::PLAYER_URL)
                    .and_then(|url| url.join(&path))
                    .map_err(anyhow::Error::from)?;
                self.window.navigate(url).map_err(anyhow::Error::from)?;
            }
            if since.elapsed() > Duration::from_secs(45) {
                return failed("no play button on the track page");
            }
        };
        self.wait_ad_free().await?;
        match self.press("playPage()").await?.as_str() {
            "ok" => {}
            other => return failed(&format!("could not press play ({other})")),
        }
        self.count_start()?;
        let start = self.await_start(Some(id), before).await?;
        self.note(format!(
            "playing \"{}\" after {} ms{}{}",
            start.title.as_deref().unwrap_or("?"),
            start.latency_ms,
            if start.ad_first { ", after an ad" } else { "" },
            if start.playing_id.as_deref() == Some(id) {
                ""
            } else {
                " (shown id differs)"
            },
        ));
        Ok(start)
    }

    /// Plays the current track to its end.
    async fn listen(&mut self, track: &mut Track, ending: Ending, measure: bool) -> Step<()> {
        track.ending = match ending {
            Ending::Natural => "natural",
            Ending::BeforeEnd => "paused",
        }
        .into();
        let first = self.tick().await?;
        let Some(key) = first.track_key() else {
            return failed("no track to listen to");
        };
        let since = Instant::now();
        let mut still_since = Instant::now();
        let mut last_position = -1.0;
        let mut rate_from: Option<(f64, f64)> = None;
        let mut measured = false;
        let mut lost_since: Option<Instant> = None;
        loop {
            let probe = self.tick().await?;
            let duration = track.duration_secs.unwrap_or(0.0);
            if measure && !measured && probe.now() == Now::Track && probe.playing() {
                let settle = Duration::from_secs_f64((duration * 0.1).clamp(2.0, 20.0));
                if since.elapsed() >= settle {
                    measured = true;
                    self.signals.measure("playing", false).await;
                }
            }
            match probe.track_key() {
                // An ad, or the player between tracks.
                None => {
                    still_since = Instant::now();
                    if lost_since.get_or_insert_with(Instant::now).elapsed() > AD_LIMIT {
                        return failed("the player stayed in an ad or an unrecognised state");
                    }
                    continue;
                }
                Some(other) if other != key => {
                    self.note("the player moved on to another track");
                    return self.stop_follow_on().await;
                }
                Some(_) => lost_since = None,
            }
            track.duration_secs = probe.shown_duration.or(track.duration_secs);
            let Some(position) = probe.position() else {
                continue;
            };
            track.reached_secs = track.reached_secs.max(position);
            if let Some(duration) = track.duration_secs {
                track.whole_track = !track.seeked && track.reached_secs >= duration - 5.0;
            }
            if measure && let Some(media) = probe.media.as_ref().filter(|m| !m.paused) {
                let reading = (media.current_time, media.decoded_bytes);
                match rate_from {
                    None if since.elapsed() > Duration::from_secs(3) => rate_from = Some(reading),
                    Some(from) if reading.0 - from.0 <= 90.0 => {
                        self.report.audio_kbps = kbps(from, reading).or(self.report.audio_kbps);
                    }
                    _ => {}
                }
            }
            let remaining = probe.remaining().unwrap_or(f64::MAX);
            if ending == Ending::BeforeEnd && remaining <= 2.0 {
                self.pause().await?;
                return Ok(());
            }
            if position != last_position {
                last_position = position;
                still_since = Instant::now();
            }
            let still = still_since.elapsed();
            if remaining <= 3.0 && !probe.playing() && still > Duration::from_secs(10) {
                self.note("the track ended and nothing followed");
                return Ok(());
            }
            if still > Duration::from_secs(30) {
                return failed("playback stalled or was paused from outside");
            }
        }
    }

    /// The player started something by itself: that is a start too. Pause it
    /// once it is a song.
    async fn stop_follow_on(&mut self) -> Step<()> {
        self.count_start()?;
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(15) {
            let probe = self.tick_every(FAST).await?;
            if probe.now() == Now::Track && probe.playing() {
                self.pause().await?;
                return Ok(());
            }
        }
        Ok(())
    }

    async fn test_pause(&mut self) -> Step<()> {
        let mut result = PauseResume {
            pause_ms: self.pause().await?,
            ..PauseResume::default()
        };
        if result.pause_ms.is_some() {
            let from = self.tick().await?.position();
            let to = self.wait(Duration::from_secs(4)).await?.position();
            result.held_position = matches!((from, to), (Some(a), Some(b)) if (b - a).abs() <= 1.0);
            if self.press("toggle()").await? == "ok" {
                let since = Instant::now();
                let mut clock = None;
                while since.elapsed() < Duration::from_secs(10) {
                    let probe = self.tick_every(FAST).await?;
                    let moved = probe.media.as_ref().map(|m| m.current_time);
                    if probe.playing() && matches!((clock, moved), (Some(a), Some(b)) if b > a) {
                        result.resume_ms = Some(since.elapsed().as_millis() as u64);
                        break;
                    }
                    clock = moved;
                }
            }
        }
        self.note(format!(
            "pause {:?} ms, resume {:?} ms",
            result.pause_ms, result.resume_ms
        ));
        self.report.pause_resume = Some(result);
        Ok(())
    }

    async fn test_seek(&mut self, fraction: f64) -> Step<()> {
        let mut outcome = Seek {
            to_fraction: fraction,
            method: "failed".into(),
            latency_ms: None,
        };
        'methods: for method in ["range", "pointer"] {
            let probe = self.wait_ad_free().await?;
            let Some(duration) = probe.shown_duration else {
                break;
            };
            let target = duration * fraction;
            if self.press(&format!("seek({fraction}, '{method}')")).await? != "ok" {
                continue;
            }
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(8) {
                let probe = self.tick_every(FAST).await?;
                let near = probe
                    .position()
                    .is_some_and(|p| p >= target - 3.0 && p <= target + 12.0);
                if near && probe.playing() {
                    outcome.method = method.into();
                    outcome.latency_ms = Some(since.elapsed().as_millis() as u64);
                    break 'methods;
                }
            }
        }
        self.note(format!(
            "seek to {:.0} %: {} {:?} ms",
            fraction * 100.0,
            outcome.method,
            outcome.latency_ms
        ));
        self.report.seeks.push(outcome);
        Ok(())
    }

    async fn test_next(&mut self) -> Step<()> {
        self.pace(false).await?;
        let before = self.wait_ad_free().await?.track_key();
        match self.press("next()").await?.as_str() {
            "ok" => {}
            other => {
                self.note(format!("next could not be pressed ({other})"));
                return Ok(());
            }
        }
        self.count_start()?;
        let start = self.await_start(None, before).await?;
        self.note(format!("next: playing after {} ms", start.latency_ms));
        self.report.next = Some(start);
        self.wait(Duration::from_secs(8)).await?;
        self.pause().await?;
        Ok(())
    }

    /// Loads the player and refuses to go on unless it is a logged-in free
    /// account.
    async fn load_player(&mut self, allow_no_upgrade: bool) -> Step<()> {
        if !self.fake {
            let url = Url::parse(webview::PLAYER_URL).map_err(anyhow::Error::from)?;
            self.window.navigate(url).map_err(anyhow::Error::from)?;
        }
        let since = Instant::now();
        loop {
            let probe = self.tick().await?;
            if probe.ready && (probe.has_player || probe.upgrade_button) {
                break;
            }
            if since.elapsed() > Duration::from_secs(90) {
                return failed("the web player did not appear");
            }
        }
        let probe = self.wait(Duration::from_secs(6)).await?;
        if probe.logged_out {
            return Err(Halt::Safety(StopReason::SessionRejected {
                detail: "the player shows the log-in button".into(),
            }));
        }
        if !probe.upgrade_button && !allow_no_upgrade {
            return failed(
                "no upgrade button, so this may not be the free account; nothing was played. \
                 If it is the free one, run again with -AllowNoUpgradeButton",
            );
        }
        Ok(())
    }

    async fn sequence(&mut self, ids: &[String], allow_no_upgrade: bool) -> Step<()> {
        self.load_player(allow_no_upgrade).await?;
        for (index, id) in ids.iter().enumerate() {
            self.note(format!("track {} of {}", index + 1, ids.len()));
            let mut track = Track {
                requested_id: id.clone(),
                ..Track::default()
            };
            let result = self.one_track(index, ids.len(), &mut track).await;
            self.report.tracks.push(track);
            self.report.save(&self.report_path)?;
            result?;
        }
        Ok(())
    }

    /// The first track runs to its natural end, the second tests the controls,
    /// the third "next", the rest are plain listening so ads can come.
    async fn one_track(&mut self, index: usize, count: usize, track: &mut Track) -> Step<()> {
        track.start = Some(self.start_track(&track.requested_id.clone()).await?);
        track.duration_secs = self.tick().await?.shown_duration;
        let short = Duration::from_secs(if self.fake { 3 } else { 10 });
        match index {
            0 => self.listen(track, Ending::Natural, true).await,
            1 => {
                self.wait(short).await?;
                self.test_pause().await?;
                track.seeked = true;
                for fraction in [0.5, 0.1, 0.75] {
                    self.wait(short.min(Duration::from_secs(8))).await?;
                    self.test_seek(fraction).await?;
                }
                self.listen(track, Ending::BeforeEnd, false).await
            }
            2 => {
                self.wait(short * 2).await?;
                track.reached_secs = self.tick().await?.position().unwrap_or(0.0);
                track.ending = "next".into();
                self.test_next().await
            }
            _ => {
                let ending = if index + 1 == count {
                    Ending::Natural
                } else {
                    Ending::BeforeEnd
                };
                self.listen(track, ending, false).await
            }
        }
    }

    /// Runs everything, then closes the player and has RAM measured again.
    pub async fn finish(mut self, ids: &[String], allow_no_upgrade: bool) -> anyhow::Result<bool> {
        let result = self.sequence(ids, allow_no_upgrade).await;
        if let Some((index, since)) = self.ad.take() {
            self.report.ads[index].lasted_secs = since.elapsed().as_secs_f64().round();
        }
        match result {
            Ok(()) => self.report.finished = true,
            Err(Halt::Safety(reason)) => {
                self.note(format!("STOPPED: {reason}"));
                self.ledger.record_stop(unix_now(), reason.clone());
                self.ledger.save(&self.ledger_path)?;
                self.report.stopped_by = Some(reason);
            }
            Err(Halt::Failed(error)) => {
                self.note(format!("FAILED: {error:#}"));
                self.report.failure = Some(format!("{error:#}"));
                if let Ok(Some(ids)) = webview::call::<Vec<String>>(&self.window, "testids()").await
                {
                    self.note(format!("elements on the page: {}", ids.join(" ")));
                }
                if let Ok(Some(found)) =
                    webview::call::<serde_json::Value>(&self.window, "diagnostics()").await
                {
                    self.note(format!("player diagnostics: {found}"));
                }
            }
        }
        // Closing the window ends all of its requests.
        self.window.destroy()?;
        self.note("player window closed");
        self.report.save(&self.report_path)?;
        self.signals.measure("closed", true).await;
        Ok(self.report.finished)
    }
}
