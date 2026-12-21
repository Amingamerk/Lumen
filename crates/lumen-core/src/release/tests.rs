use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use semver::Version;

use super::*;
use crate::library::testing::memory;

/// Answers every request the same way and counts them.
struct Fake {
    answer: Result<Option<String>, CheckError>,
    asked: AtomicUsize,
}

impl Fake {
    fn new(answer: Result<Option<String>, CheckError>) -> Self {
        Self {
            answer,
            asked: AtomicUsize::new(0),
        }
    }

    fn tag(tag: &str) -> Self {
        Self::new(Ok(Some(tag.to_owned())))
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl LatestRelease for Fake {
    async fn latest_tag(&self) -> Result<Option<String>, CheckError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.answer.clone()
    }
}

const NOW: u64 = 1_800_000_000_000;

fn library() -> Arc<Library> {
    Arc::new(memory().0)
}

fn running() -> Version {
    Version::new(1, 0, 0)
}

async fn run(source: &Fake, library: &Arc<Library>, now: u64) -> Option<String> {
    check(source, library, &running(), now, 0)
        .await
        .map(|update| update.version)
}

#[test]
fn only_a_later_version_is_newer() {
    for (tag, expected) in [
        ("v1.0.1", Some("1.0.1")),
        ("v1.10.0", Some("1.10.0")),
        ("2.0.0", Some("2.0.0")),
        ("v1.0.0", None),
        ("v0.9.9", None),
        ("v1.0.0-rc.1", None),
        ("v1.1", None),
        ("nightly", None),
        ("v1.1.0/../../x", None),
    ] {
        let update = newer(tag, &running());
        assert_eq!(
            update.as_ref().map(|update| update.version.as_str()),
            expected,
            "{tag}"
        );
    }
}

#[test]
fn the_link_is_the_release_page_of_the_tag() {
    assert_eq!(
        newer("v1.2.0", &running()).unwrap().url,
        "https://github.com/Amingamerk/Lumen/releases/tag/v1.2.0"
    );
}

#[tokio::test]
async fn github_is_asked_once_a_day_and_the_answer_is_remembered() {
    let library = library();
    let source = Fake::tag("v1.1.0");

    assert_eq!(run(&source, &library, NOW).await.as_deref(), Some("1.1.0"));
    // A later launch the same day still shows the notice, without asking.
    let again = run(&source, &library, NOW + DAY_MS - 1).await;
    assert_eq!(again.as_deref(), Some("1.1.0"));
    assert_eq!(source.asked(), 1);

    run(&source, &library, NOW + DAY_MS).await;
    assert_eq!(source.asked(), 2);
}

#[tokio::test]
async fn a_remembered_release_is_not_news_once_it_is_installed() {
    let library = library();
    let source = Fake::tag("v1.1.0");
    run(&source, &library, NOW).await;

    let installed = check(&source, &library, &Version::new(1, 1, 0), NOW + 1, 0).await;

    assert_eq!(installed, None);
}

#[tokio::test]
async fn no_published_release_is_a_good_answer() {
    let library = library();
    let source = Fake::new(Ok(None));

    assert_eq!(run(&source, &library, NOW).await, None);
    run(&source, &library, NOW + DAY_MS).await;

    assert_eq!(source.asked(), 2);
}

#[tokio::test]
async fn failures_in_a_row_wait_longer_with_jitter_up_to_a_week() {
    let library = library();
    let source = Fake::new(Err(CheckError::Network));
    let jitter = 60_000;
    let mut now = NOW;

    for days in [1, 2, 4, 7, 7] {
        check(&source, &library, &running(), now, jitter).await;
        let asked = source.asked();
        now += days * DAY_MS + jitter - 1;
        run(&source, &library, now).await;
        assert_eq!(source.asked(), asked, "{days} days");
        now += 1;
    }
}

#[tokio::test]
async fn a_429_waits_as_long_as_github_asks() {
    let library = library();
    let source = Fake::new(Err(CheckError::RateLimited {
        retry_after: Some(Duration::from_millis(10 * DAY_MS)),
    }));

    run(&source, &library, NOW).await;
    run(&source, &library, NOW + 10 * DAY_MS - 1).await;
    assert_eq!(source.asked(), 1);

    run(&source, &library, NOW + 10 * DAY_MS).await;
    assert_eq!(source.asked(), 2);
}

#[tokio::test]
async fn a_failed_check_keeps_the_release_found_before() {
    let library = library();
    run(&Fake::tag("v1.1.0"), &library, NOW).await;

    let source = Fake::new(Err(CheckError::Network));
    let update = run(&source, &library, NOW + DAY_MS).await;

    assert_eq!(update.as_deref(), Some("1.1.0"));
}

#[tokio::test]
async fn a_clock_set_back_asks_again() {
    let library = library();
    let source = Fake::tag("v1.0.0");
    run(&source, &library, NOW).await;

    run(&source, &library, NOW - 1).await;

    assert_eq!(source.asked(), 2);
}
