//! Spike #79: Spotify's own web player in a hidden WebView2 window, driven from
//! Rust. Started by `run.ps1`.

mod gate;
mod probe;
mod report;
mod runner;
mod safety;
mod session;
mod webview;

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use gate::Ledger;
use report::Report;
use runner::{Run, Signals, unix_now};
use safety::Seen;
use tauri::{AppHandle, Listener, Manager, RunEvent, Url};
use tokio::{sync::mpsc::UnboundedReceiver, time::sleep};

const OK: i32 = 0;
const ERROR: i32 = 1;
const BLOCKED: i32 = 2;
const LOGIN_NEEDED: i32 = 3;

#[derive(Debug, Clone, Default)]
struct Args {
    mode: String,
    fake: bool,
    visible: bool,
    allow_no_upgrade: bool,
    clear_stop: bool,
    data: PathBuf,
    results: PathBuf,
    tracks: PathBuf,
    count: usize,
}

fn parse(mut words: impl Iterator<Item = String>) -> anyhow::Result<Args> {
    let mut args = Args {
        mode: words
            .next()
            .context("usage: <status|check|login|run|forget> [options]")?,
        count: 6,
        ..Args::default()
    };
    while let Some(word) = words.next() {
        let mut value = || {
            words
                .next()
                .with_context(|| format!("{word} needs a value"))
        };
        match word.as_str() {
            "--fake" => args.fake = true,
            "--visible" => args.visible = true,
            "--allow-no-upgrade-button" => args.allow_no_upgrade = true,
            "--clear-stop" => args.clear_stop = true,
            "--data" => args.data = value()?.into(),
            "--results" => args.results = value()?.into(),
            "--tracks" => args.tracks = value()?.into(),
            "--count" => args.count = value()?.parse()?,
            _ => bail!("unknown option {word}"),
        }
    }
    if args.data.as_os_str().is_empty() {
        bail!("--data is required");
    }
    Ok(args)
}

/// Track ids, one per line, `#` for comments.
fn track_list(text: &str, count: usize) -> anyhow::Result<Vec<String>> {
    let ids: Vec<String> = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    // The ids are put into a script, so nothing else may pass.
    if let Some(bad) = ids
        .iter()
        .find(|id| id.len() != 22 || !id.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        bail!("not a track id: {bad}");
    }
    if !(3..=12).contains(&count) || ids.len() < count {
        bail!("choose 3 to 12 tracks, no more than the list holds");
    }
    Ok(ids.into_iter().take(count).collect())
}

fn ledger_of(args: &Args) -> (PathBuf, anyhow::Result<Ledger>) {
    let name = if args.fake {
        "fake-ledger.json"
    } else {
        "ledger.json"
    };
    let path = args.data.join(name);
    let ledger = Ledger::load(&path).context("the pacing ledger is damaged");
    (path, ledger)
}

/// Whether a run may start: not blocked, and logged in.
fn status(args: &Args) -> anyhow::Result<i32> {
    let (path, ledger) = ledger_of(args);
    let mut ledger = ledger?;
    if args.clear_stop {
        ledger.clear_stop();
        ledger.save(&path)?;
    }
    if let Some(stop) = ledger.blocked(unix_now()) {
        if matches!(stop.reason, gate::StopReason::SessionRejected { .. }) {
            println!("the saved login was rejected, a new login is needed");
            return Ok(LOGIN_NEEDED);
        }
        match stop.until {
            Some(until) => println!(
                "blocked: {}. Cool-down ends in {} minutes.",
                stop.reason,
                (until - unix_now()).div_ceil(60)
            ),
            None => println!(
                "blocked: {}. Read the results first; -ClearStop lifts it.",
                stop.reason
            ),
        }
        return Ok(BLOCKED);
    }
    if !args.fake && !session::exists(session::SERVICE)? {
        println!("not logged in");
        return Ok(LOGIN_NEEDED);
    }
    println!("ready");
    Ok(OK)
}

fn remove_profile(args: &Args, name: &str) -> anyhow::Result<()> {
    match std::fs::remove_dir_all(args.data.join(name)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

async fn login(app: &AppHandle, args: &Args) -> anyhow::Result<i32> {
    // A left-over (rejected) cookie must not pass for a new login.
    remove_profile(args, "profile")?;
    let window = webview::open(app, args.data.join("profile"), true, false)?;
    window.navigate(Url::parse(webview::LOGIN_URL)?)?;
    println!("Log in with the separate FREE account in the window. It closes by itself.");
    let since = Instant::now();
    let mut found_at = None;
    loop {
        sleep(Duration::from_secs(1)).await;
        if app.get_webview_window("spotify").is_none() {
            bail!("the login window was closed before the login finished");
        }
        if since.elapsed() > Duration::from_secs(900) {
            bail!("login timed out");
        }
        let Some(sp_dc) = webview::sp_dc(&window)? else {
            continue;
        };
        // Wait for the redirect to the player, so the profile is complete.
        let found: Instant = *found_at.get_or_insert_with(Instant::now);
        let at_player = window.url()?.host_str() == Some("open.spotify.com");
        let waited = found.elapsed();
        if (at_player && waited > Duration::from_secs(5)) || waited > Duration::from_secs(60) {
            session::save(session::SERVICE, &sp_dc)?;
            break;
        }
    }
    let (path, ledger) = ledger_of(args);
    let mut ledger = ledger?;
    ledger.logged_in();
    ledger.save(&path)?;
    window.destroy()?;
    // Gives WebView2 time to write the cookies to the profile.
    sleep(Duration::from_secs(3)).await;
    println!("logged in; the session is saved");
    Ok(OK)
}

/// Everything that can be tried without an account: the hidden window on the
/// login page, Widevine, the response watcher and one anonymous track page.
async fn check(app: &AppHandle, args: &Args, ids: &[String]) -> anyhow::Result<i32> {
    let signals = Signals(args.data.clone());
    let window = webview::open(app, args.data.join("check-profile"), false, false)?;
    let mut responses = webview::watch_responses(&window).await?;
    window.navigate(Url::parse(webview::LOGIN_URL)?)?;
    sleep(Duration::from_secs(15)).await;
    let mut environment = serde_json::Value::Null;
    for _ in 0..20 {
        environment = webview::call(&window, "environment()")
            .await?
            .unwrap_or_default();
        if environment["widevine"].as_str() != Some("pending") && !environment.is_null() {
            break;
        }
        sleep(Duration::from_millis(500)).await;
    }
    let visible = window.is_visible()?;
    let mut seen = drain(&mut responses);
    let mut result = serde_json::json!({
        "window_visible": visible,
        "login_page": environment,
        "responses_seen": seen.len(),
    });
    println!("login page: {result}");
    signals.measure("check-open", true).await;

    if !seen.iter().any(|s| s.status == 429) {
        let url = Url::parse(webview::PLAYER_URL)?.join(&format!("/track/{}", ids[0]))?;
        window.navigate(url)?;
        sleep(Duration::from_secs(15)).await;
        let probe: Option<serde_json::Value> = webview::call(&window, "state()").await?;
        let testids: Option<Vec<String>> = webview::call(&window, "testids()").await?;
        println!("track page without an account: {probe:?}");
        result["track_page"] = serde_json::json!({"state": probe, "elements": testids});
        signals.measure("check-player", true).await;
        seen.extend(drain(&mut responses));
    }
    let rate_limited = seen.iter().any(|s| s.status == 429);
    let mut report = Report {
        mode: "check".into(),
        started_unix: unix_now(),
        ..Report::default()
    };
    for response in seen.iter().filter(|s| s.status >= 400) {
        let key = format!("{} {}", response.endpoint.name(), response.status);
        *report.http_errors.entry(key).or_default() += 1;
    }
    if let Some(reason) = seen
        .into_iter()
        .find_map(|s| s.stop.filter(|_| s.status == 429))
    {
        let (path, ledger) = ledger_of(args);
        let mut ledger = ledger?;
        ledger.record_stop(unix_now(), reason.clone());
        ledger.save(&path)?;
        report.stopped_by = Some(reason);
    }
    report.finished = !rate_limited && !visible;
    report.environment = Some(result);
    window.destroy()?;
    report.save(&args.results)?;
    signals.measure("closed", true).await;
    Ok(if report.finished { OK } else { ERROR })
}

fn drain(responses: &mut UnboundedReceiver<Seen>) -> Vec<Seen> {
    std::iter::from_fn(|| responses.try_recv().ok()).collect()
}

async fn run(app: &AppHandle, args: &Args, ids: &[String]) -> anyhow::Result<i32> {
    let allowed = status(&Args {
        clear_stop: false,
        ..args.clone()
    })?;
    if allowed != OK {
        return Ok(allowed);
    }
    let (ledger_path, ledger) = ledger_of(args);
    let profile = if args.fake { "fake-profile" } else { "profile" };
    let window = webview::open(app, args.data.join(profile), args.visible, args.fake)?;
    let responses = webview::watch_responses(&window).await?;
    if !args.fake {
        match webview::sp_dc(&window)? {
            Some(sp_dc) => session::save(session::SERVICE, &sp_dc)?,
            None => {
                session::forget(session::SERVICE)?;
                println!("the profile holds no login");
                return Ok(LOGIN_NEEDED);
            }
        }
    }
    let report = Report {
        mode: if args.fake { "fake" } else { "live" }.into(),
        started_unix: unix_now(),
        ..Report::default()
    };
    let limits = if args.fake { gate::FAKE } else { gate::LIVE };
    let run = Run::new(
        window,
        responses,
        ledger?,
        ledger_path,
        limits,
        report,
        args.results.clone(),
        Signals(args.data.clone()),
        args.fake,
    );
    Ok(if run.finish(ids, args.allow_no_upgrade).await? {
        OK
    } else {
        ERROR
    })
}

fn forget(args: &Args) -> anyhow::Result<i32> {
    session::forget(session::SERVICE)?;
    for profile in ["profile", "check-profile", "fake-profile"] {
        remove_profile(args, profile)?;
    }
    println!("session and profiles removed; the pacing ledger is kept");
    Ok(OK)
}

async fn dispatch(app: AppHandle, args: Args) -> anyhow::Result<i32> {
    let ids = || -> anyhow::Result<Vec<String>> {
        let text = std::fs::read_to_string(&args.tracks).context("cannot read the track list")?;
        track_list(&text, args.count)
    };
    match args.mode.as_str() {
        "login" => login(&app, &args).await,
        "check" => check(&app, &args, &ids()?).await,
        "run" => run(&app, &args, &ids()?).await,
        other => bail!("unknown mode {other}"),
    }
}

fn main() -> anyhow::Result<()> {
    let args = parse(std::env::args().skip(1))?;
    std::fs::create_dir_all(&args.data)?;
    // These two need no window.
    match args.mode.as_str() {
        "status" => std::process::exit(status(&args)?),
        "forget" => std::process::exit(forget(&args)?),
        _ => {}
    }
    let app = tauri::Builder::default()
        .setup(move |app| {
            app.listen_any("player-state", |event| {
                println!("  state {}", event.payload())
            });
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let code = dispatch(handle.clone(), args)
                    .await
                    .unwrap_or_else(|error| {
                        eprintln!("error: {error:#}");
                        ERROR
                    });
                handle.exit(code);
            });
            Ok(())
        })
        .build(tauri::generate_context!())?;
    let code = app.run_return(|_, event| {
        // The app stays up with no window, to measure RAM after closing it.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_committed_track_list() {
        let ids = track_list(include_str!("../tracks.txt"), 6).unwrap();
        assert_eq!(ids.len(), 6);
    }

    #[test]
    fn refuses_anything_but_track_ids() {
        assert!(track_list("a'); alert(1); ('aaaaaaa\n", 3).is_err());
        let three =
            "0000000000000000000001 # one\n0000000000000000000002\n0000000000000000000003\n";
        assert_eq!(track_list(three, 3).unwrap().len(), 3);
        assert!(track_list(three, 4).is_err());
    }

    #[test]
    fn parses_options() {
        let words = "run --fake --data d --count 4"
            .split(' ')
            .map(str::to_owned);
        let args = parse(words).unwrap();
        assert!(args.fake && args.count == 4 && args.mode == "run");
        assert!(parse(std::iter::once("run".to_owned())).is_err());
    }
}
