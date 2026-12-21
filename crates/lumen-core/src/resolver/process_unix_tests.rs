//! The Unix runner: each run is a process group of its own, killed as a whole.

use std::sync::Arc;

use super::*;

fn sh() -> PathBuf {
    PathBuf::from("/bin/sh")
}

fn script(text: &str) -> Vec<OsString> {
    vec!["-c".into(), text.into()]
}

/// A run whose child starts a long sleep of its own, and writes the sleep's pid
/// to `ready`. Only killing the whole group ends the sleep.
fn sleeping_grandchild(ready: &Path) -> Vec<OsString> {
    script(&format!(
        "sleep 120 & echo $! > '{}'; wait",
        ready.display()
    ))
}

async fn pid_of(ready: &Path) -> u32 {
    for _ in 0..500 {
        if let Some(pid) = std::fs::read_to_string(ready)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the grandchild never started");
}

/// Whether the process is gone, or only waiting to be reaped.
fn gone(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|stat| {
            stat.rsplit(')')
                .next()
                .unwrap_or("")
                .trim_start()
                .starts_with('Z')
        })
        .unwrap_or(true)
}

async fn wait_until_gone(pid: u32) {
    for _ in 0..500 {
        if gone(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("process {pid} outlived its run");
}

#[tokio::test]
async fn hands_back_the_output_of_a_finished_run() {
    let output = Sidecars::default()
        .execute(
            &sh(),
            script("echo out; echo err >&2; exit 3"),
            TIMEOUT,
            false,
        )
        .await
        .unwrap();

    assert!(!output.success);
    assert_eq!(output.stdout, b"out\n");
    assert_eq!(output.stderr, b"err\n");
}

#[tokio::test]
async fn a_run_hands_the_v8_flags_down_to_the_processes_it_starts() {
    let output = Sidecars::default()
        .execute(&sh(), script("echo \"$DENO_V8_FLAGS\""), TIMEOUT, false)
        .await
        .unwrap();

    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "--optimize-for-size,--single-threaded-gc"
    );
}

#[tokio::test]
async fn a_timeout_kills_the_whole_group() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");

    let outcome = Sidecars::default()
        .execute(
            &sh(),
            sleeping_grandchild(&ready),
            Duration::from_secs(2),
            false,
        )
        .await;

    assert_eq!(outcome.err(), Some(ResolveError::TimedOut));
    wait_until_gone(pid_of(&ready).await).await;
}

#[tokio::test]
async fn a_dropped_run_kills_the_whole_group() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let sidecars = Sidecars::default();

    let program = sh();
    let mut run = Box::pin(sidecars.execute(&program, sleeping_grandchild(&ready), TIMEOUT, false));
    let pid = tokio::select! {
        pid = pid_of(&ready) => pid,
        outcome = &mut run => panic!("the run ended early: {:?}", outcome.err()),
    };
    drop(run);

    wait_until_gone(pid).await;
}

#[tokio::test]
async fn a_shutdown_kills_the_whole_group_and_refuses_new_runs() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let sidecars = Arc::new(Sidecars::default());
    let running = sidecars.clone();
    let args = sleeping_grandchild(&ready);
    let run = tokio::spawn(async move { running.execute(&sh(), args, TIMEOUT, false).await });
    let pid = pid_of(&ready).await;

    sidecars.shut_down();

    assert_eq!(run.await.unwrap().err(), Some(ResolveError::Closed));
    let refused = sidecars.execute(&sh(), Vec::new(), TIMEOUT, false).await;
    assert_eq!(refused.err(), Some(ResolveError::Closed));
    wait_until_gone(pid).await;
}
