//! Artwork through its public face: addresses in, thumbnails out, with a fake
//! image host and a clock moved by hand.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Url;

use super::*;

const COVER: &str = "https://i.ytimg.com/vi/cover/hq720.jpg";

/// A picture of noise, so that it does not compress to nothing.
fn picture(seed: u8, width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_fn(width, height, |x, y| {
        let n = x
            .wrapping_mul(2_654_435_761)
            .wrapping_add(y.wrapping_mul(40_503))
            .wrapping_add(u32::from(seed).wrapping_mul(97));
        image::Rgb([(n >> 3) as u8, (n >> 11) as u8, (n >> 19) as u8])
    });
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

fn dimensions(jpeg: &[u8]) -> (u32, u32) {
    let image = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap();
    (image.width(), image.height())
}

type Answer = Result<Vec<u8>, FetchError>;

/// An image host that answers from a table and counts what it was asked.
#[derive(Clone, Default)]
struct FakeHost {
    answers: Arc<Mutex<HashMap<String, Answer>>>,
    asked: Arc<Mutex<Vec<String>>>,
    /// While set, no answer comes until it is taken away.
    held: tokio::sync::watch::Sender<bool>,
    /// Addresses whose answers are held one by one.
    held_back: tokio::sync::watch::Sender<HashSet<String>>,
}

impl FakeHost {
    fn hold(&self, held: bool) {
        self.held.send_replace(held);
    }

    fn hold_back(&self, address: &str) {
        self.held_back.send_modify(|held| {
            held.insert(address.to_owned());
        });
    }

    fn release(&self, address: &str) {
        self.held_back.send_modify(|held| {
            held.remove(address);
        });
    }

    fn serving(self, address: &str, answer: Result<Vec<u8>, FetchError>) -> Self {
        self.answers
            .lock()
            .unwrap()
            .insert(address.to_owned(), answer);
        self
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Fetch for FakeHost {
    async fn get(&self, url: Url) -> Result<Vec<u8>, FetchError> {
        self.asked.lock().unwrap().push(url.to_string());
        // A real fetch takes a while; let the other callers arrive.
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
        let mut held = self.held.subscribe();
        held.wait_for(|held| !held).await.unwrap();
        let mut held_back = self.held_back.subscribe();
        held_back
            .wait_for(|held| !held.contains(url.as_str()))
            .await
            .unwrap();
        self.answers
            .lock()
            .unwrap()
            .get(url.as_str())
            .cloned()
            .unwrap_or(Err(FetchError::Status(404)))
    }
}

#[derive(Clone, Default)]
struct HandClock(Arc<AtomicU64>);

impl HandClock {
    fn advance(&self, by: Duration) {
        self.0
            .fetch_add(u64::try_from(by.as_millis()).unwrap(), Ordering::SeqCst);
    }
}

impl Clock for HandClock {
    fn now(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::SeqCst))
    }

    fn jitter_ms(&self) -> u64 {
        0
    }
}

fn cache_in(
    dir: &std::path::Path,
    host: &FakeHost,
    clock: &HandClock,
    cap: u64,
) -> ArtCache<FakeHost, HandClock> {
    ArtCache::open(host.clone(), clock.clone(), dir.to_path_buf(), cap).unwrap()
}

fn open(host: &FakeHost) -> (tempfile::TempDir, ArtCache<FakeHost, HandClock>) {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path(), host, &HandClock::default(), CACHE_CAP_BYTES);
    (dir, cache)
}

fn bytes_on_disk(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum()
}

#[tokio::test]
async fn an_address_off_the_allowlist_is_refused_and_never_fetched() {
    let host = FakeHost::default();
    let (_dir, cache) = open(&host);

    for address in [
        "https://evil.example/a.jpg",
        "http://i.ytimg.com/a.jpg",
        "https://i.ytimg.com.evil.example/a.jpg",
        "file:///C:/Windows/win.ini",
        "http://127.0.0.1:8080/a.jpg",
    ] {
        let result = cache.get(address, Size::Small).await;
        assert_eq!(result, Err(ArtError::NotAllowed), "{address}");
    }

    assert_eq!(host.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn concurrent_requests_for_one_picture_fetch_it_once() {
    let host = FakeHost::default().serving(COVER, Ok(picture(1, 544, 544)));
    let (_dir, cache) = open(&host);

    let (a, b, c, d) = tokio::join!(
        cache.get(COVER, Size::Small),
        cache.get(COVER, Size::Small),
        cache.get(COVER, Size::Large),
        cache.get(COVER, Size::Small),
    );

    assert!(a.is_ok() && b.is_ok() && c.is_ok() && d.is_ok());
    assert_eq!(host.asked().len(), 1);
    // Both sizes were made from that one fetch.
    cache.get(COVER, Size::Large).await.unwrap();
    assert_eq!(host.asked().len(), 1);
}

#[tokio::test]
async fn a_picture_is_cut_square_and_resized_to_the_size_asked() {
    let host = FakeHost::default().serving(COVER, Ok(picture(2, 800, 450)));
    let (_dir, cache) = open(&host);

    let small = cache.get(COVER, Size::Small).await.unwrap();
    let large = cache.get(COVER, Size::Large).await.unwrap();

    assert_eq!(dimensions(&small), (64, 64));
    assert_eq!(dimensions(&large), (300, 300));
}

#[tokio::test]
async fn a_picture_that_is_no_picture_is_refused_and_not_kept() {
    let host = FakeHost::default().serving(COVER, Ok(b"<html>not an image</html>".to_vec()));
    let (dir, cache) = open(&host);

    let result = cache.get(COVER, Size::Small).await;

    assert!(matches!(result, Err(ArtError::Decode(_))), "{result:?}");
    assert_eq!(bytes_on_disk(dir.path()), 0);
}

#[tokio::test]
async fn a_picture_with_too_many_pixels_is_refused() {
    // Small to send, large to decode.
    let huge = picture(3, 3_000, 8);
    let host = FakeHost::default().serving(COVER, Ok(huge));
    let (_dir, cache) = open(&host);

    let result = cache.get(COVER, Size::Small).await;

    assert!(matches!(result, Err(ArtError::Decode(_))), "{result:?}");
}

#[tokio::test]
async fn kept_pictures_show_without_the_network() {
    let host = FakeHost::default().serving(COVER, Ok(picture(4, 544, 544)));
    let dir = tempfile::tempdir().unwrap();
    let clock = HandClock::default();
    let first = cache_in(dir.path(), &host, &clock, CACHE_CAP_BYTES);
    let before = first.get(COVER, Size::Small).await.unwrap();
    drop(first);

    // The next run, offline: the host answers nothing.
    let offline = FakeHost::default();
    let second = cache_in(dir.path(), &offline, &clock, CACHE_CAP_BYTES);
    let after = second.get(COVER, Size::Small).await.unwrap();

    assert_eq!(before, after);
    assert_eq!(offline.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn the_disk_cache_stays_under_its_cap_and_drops_the_oldest_first() {
    let covers: Vec<String> = (0..4)
        .map(|n| format!("https://i.ytimg.com/vi/cover{n}/hq720.jpg"))
        .collect();
    let mut host = FakeHost::default();
    for (n, cover) in covers.iter().enumerate() {
        host = host.serving(cover, Ok(picture(u8::try_from(n).unwrap(), 544, 544)));
    }
    // One picture's two sizes weigh this much; the cap holds two pictures.
    let measure = tempfile::tempdir().unwrap();
    let probe = cache_in(
        measure.path(),
        &host,
        &HandClock::default(),
        CACHE_CAP_BYTES,
    );
    probe.get(&covers[0], Size::Large).await.unwrap();
    let one = bytes_on_disk(measure.path());
    let cap = one * 5 / 2;
    host.asked.lock().unwrap().clear();

    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path(), &host, &HandClock::default(), cap);
    for cover in &covers[..3] {
        cache.get(cover, Size::Large).await.unwrap();
    }

    assert!(bytes_on_disk(dir.path()) <= cap);
    // The newest is still kept, the oldest was dropped.
    host.asked.lock().unwrap().clear();
    cache.get(&covers[2], Size::Large).await.unwrap();
    assert_eq!(host.asked(), Vec::<String>::new());
    cache.get(&covers[0], Size::Large).await.unwrap();
    assert_eq!(host.asked(), vec![covers[0].clone()]);
}

#[tokio::test]
async fn after_a_429_nothing_is_fetched_until_the_wait_has_passed() {
    let slow = FetchError::RateLimited {
        retry_after: Some(Duration::from_secs(120)),
    };
    let host = FakeHost::default().serving(COVER, Err(slow)).serving(
        "https://i.ytimg.com/vi/other/hq720.jpg",
        Ok(picture(5, 544, 544)),
    );
    let dir = tempfile::tempdir().unwrap();
    let clock = HandClock::default();
    let cache = cache_in(dir.path(), &host, &clock, CACHE_CAP_BYTES);

    let first = cache.get(COVER, Size::Small).await;
    let other = "https://i.ytimg.com/vi/other/hq720.jpg";
    let during = cache.get(other, Size::Small).await;

    assert!(matches!(
        first,
        Err(ArtError::Fetch(FetchError::RateLimited { .. }))
    ));
    assert_eq!(during, Err(ArtError::BackedOff));
    assert_eq!(host.asked().len(), 1);

    clock.advance(Duration::from_secs(119));
    assert_eq!(
        cache.get(other, Size::Small).await,
        Err(ArtError::BackedOff)
    );
    clock.advance(Duration::from_secs(2));
    assert!(cache.get(other, Size::Small).await.is_ok());
}

#[tokio::test]
async fn repeated_429s_without_a_retry_after_wait_longer_each_time() {
    let refusal = FetchError::RateLimited { retry_after: None };
    let host = FakeHost::default().serving(COVER, Err(refusal));
    let (dir, _) = open(&host);
    let clock = HandClock::default();
    let cache = cache_in(dir.path(), &host, &clock, CACHE_CAP_BYTES);
    let other = "https://i.ytimg.com/vi/other/hq720.jpg";

    let _ = cache.get(COVER, Size::Small).await;
    clock.advance(FIRST_BACKOFF + Duration::from_secs(2));
    // The wait is over, so this is asked again, and refused again.
    let _ = cache.get(COVER, Size::Large).await;
    clock.advance(FIRST_BACKOFF + Duration::from_secs(2));

    assert_eq!(
        cache.get(other, Size::Small).await,
        Err(ArtError::BackedOff)
    );
    assert_eq!(host.asked().len(), 2);
}

/// Has one picture refused `refusals` times in a row, then checks that nothing
/// else is fetched for `wait` after the last, to the second.
async fn assert_waits(retry_after: Option<Duration>, refusals: u32, wait: Duration) {
    let refusal = FetchError::RateLimited { retry_after };
    let host = FakeHost::default().serving(COVER, Err(refusal));
    let dir = tempfile::tempdir().unwrap();
    let clock = HandClock::default();
    let cache = cache_in(dir.path(), &host, &clock, CACHE_CAP_BYTES);

    for _ in 1..refusals {
        let _ = cache.get(COVER, Size::Small).await;
        clock.advance(Duration::from_secs(2 * 24 * 60 * 60));
    }
    let _ = cache.get(COVER, Size::Small).await;
    assert_eq!(host.asked().len(), refusals as usize);

    // Another picture, one the host does not have: asked for only once the
    // wait is over.
    let other = "https://i.ytimg.com/vi/other/hq720.jpg";
    let second = Duration::from_secs(1);
    clock.advance(wait - second);
    let during = cache.get(other, Size::Small).await;
    assert_eq!(during, Err(ArtError::BackedOff), "{retry_after:?}");
    clock.advance(second);
    let after = cache.get(other, Size::Small).await;
    assert_eq!(
        after,
        Err(ArtError::Fetch(FetchError::Status(404))),
        "{retry_after:?}"
    );
}

const MINUTE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[tokio::test]
async fn a_short_retry_after_does_not_cut_the_doubled_wait() {
    for asked in [Duration::ZERO, Duration::from_secs(5)] {
        assert_waits(Some(asked), 1, FIRST_BACKOFF).await;
        assert_waits(Some(asked), 3, 4 * FIRST_BACKOFF).await;
    }
}

#[tokio::test]
async fn a_long_retry_after_is_kept_up_to_a_day() {
    let an_hour = 60 * MINUTE;
    assert_waits(Some(an_hour), 1, an_hour).await;
    for absurd in [2 * DAY, Duration::from_secs(u64::MAX)] {
        assert_waits(Some(absurd), 1, DAY).await;
    }
}

#[tokio::test]
async fn the_doubled_wait_stops_at_fifteen_minutes() {
    assert_waits(None, 12, 15 * MINUTE).await;
    assert_waits(Some(MINUTE), 12, 15 * MINUTE).await;
}

#[tokio::test]
async fn a_later_shorter_refusal_does_not_cut_a_running_wait() {
    const FIRST: &str = "https://i.ytimg.com/vi/first/hq720.jpg";
    const SECOND: &str = "https://i.ytimg.com/vi/second/hq720.jpg";
    let refusal = |seconds| {
        Err(FetchError::RateLimited {
            retry_after: Some(Duration::from_secs(seconds)),
        })
    };
    let host = FakeHost::default()
        .serving(FIRST, refusal(3_600))
        .serving(SECOND, refusal(1));
    host.hold_back(FIRST);
    host.hold_back(SECOND);
    let dir = tempfile::tempdir().unwrap();
    let clock = HandClock::default();
    let cache = cache_in(dir.path(), &host, &clock, CACHE_CAP_BYTES);
    let (long_answered, long) = tokio::sync::oneshot::channel();

    // Both are out at once; the long wait is answered first.
    tokio::join!(
        async {
            let _ = cache.get(FIRST, Size::Small).await;
            long_answered.send(()).unwrap();
        },
        async {
            let _ = cache.get(SECOND, Size::Small).await;
        },
        async {
            while host.asked().len() < 2 {
                tokio::task::yield_now().await;
            }
            host.release(FIRST);
            long.await.unwrap();
            host.release(SECOND);
        },
    );

    clock.advance(Duration::from_secs(3_599));
    assert_eq!(
        cache.get(COVER, Size::Small).await,
        Err(ArtError::BackedOff)
    );
}

#[tokio::test]
async fn a_picture_that_failed_is_left_alone_for_a_while() {
    let host = FakeHost::default();
    let dir = tempfile::tempdir().unwrap();
    let clock = HandClock::default();
    let cache = cache_in(dir.path(), &host, &clock, CACHE_CAP_BYTES);

    let first = cache.get(COVER, Size::Small).await;
    let second = cache.get(COVER, Size::Small).await;

    assert_eq!(first, Err(ArtError::Fetch(FetchError::Status(404))));
    assert_eq!(second, Err(ArtError::RecentlyFailed));
    assert_eq!(host.asked().len(), 1);

    clock.advance(RETRY_FAILED_AFTER + Duration::from_secs(1));
    let third = cache.get(COVER, Size::Small).await;
    assert_eq!(third, Err(ArtError::Fetch(FetchError::Status(404))));
    assert_eq!(host.asked().len(), 2);
}

#[tokio::test]
async fn the_kept_large_picture_can_be_had_as_a_file() {
    let host = FakeHost::default().serving(COVER, Ok(picture(1, 640, 480)));
    let (dir, cache) = open(&host);

    let file = cache.file(COVER, Size::Large).await.unwrap();

    assert!(file.starts_with(dir.path()));
    assert_eq!(dimensions(&std::fs::read(file).unwrap()), (300, 300));
    assert_eq!(host.asked().len(), 1);
}

/// A plain picture of one color, as the image host would send it.
fn plain(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(400, 400, image::Rgb(rgb));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

#[tokio::test]
async fn a_fetched_cover_gives_its_color_once_and_from_the_cache_after() {
    let host = FakeHost::default().serving(COVER, Ok(plain([200, 30, 40])));
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path(), &host, &HandClock::default(), CACHE_CAP_BYTES);
    cache.get(COVER, Size::Large).await.unwrap();

    let first = cache
        .color(COVER)
        .await
        .unwrap()
        .expect("a red cover has a color");
    let second = cache.color(COVER).await.unwrap();

    assert_eq!(second.as_deref(), Some(first.as_str()));
    assert!(first.starts_with('#') && first.len() == 7, "{first}");
    assert_eq!(cache.colors_made(), 1);
    assert_eq!(host.asked().len(), 1, "only the thumbnail fetch itself");

    // A new start reads the color off disk.
    drop(cache);
    let reopened = cache_in(dir.path(), &host, &HandClock::default(), CACHE_CAP_BYTES);
    assert_eq!(reopened.color(COVER).await.unwrap(), Some(first));
    assert_eq!(reopened.colors_made(), 0);
}

#[tokio::test]
async fn a_grey_cover_has_no_color_and_that_is_kept_too() {
    let host = FakeHost::default().serving(COVER, Ok(plain([120, 120, 120])));
    let (_dir, cache) = open(&host);
    cache.get(COVER, Size::Small).await.unwrap();

    assert_eq!(cache.color(COVER).await.unwrap(), None);
    assert_eq!(cache.color(COVER).await.unwrap(), None);
    assert_eq!(cache.colors_made(), 1);
}

#[tokio::test]
async fn a_cover_never_fetched_has_no_color_yet_and_nothing_is_fetched() {
    let host = FakeHost::default().serving(COVER, Ok(plain([200, 30, 40])));
    let (_dir, cache) = open(&host);

    assert_eq!(cache.color(COVER).await.unwrap(), None);
    assert_eq!(host.asked(), Vec::<String>::new());
    assert_eq!(cache.colors_made(), 0);

    // Once the thumbnail is there, the color is made after all.
    cache.get(COVER, Size::Small).await.unwrap();
    assert!(cache.color(COVER).await.unwrap().is_some());
    assert_eq!(cache.colors_made(), 1);
}

#[tokio::test]
async fn the_color_of_an_address_off_the_allowlist_is_refused() {
    let host = FakeHost::default();
    let (_dir, cache) = open(&host);

    assert_eq!(
        cache.color("https://evil.example/a.jpg").await,
        Err(ArtError::NotAllowed)
    );
}

#[tokio::test]
async fn a_dropped_picture_takes_its_color_along() {
    const OTHER: &str = "https://i.ytimg.com/vi/other/hq720.jpg";
    let host = FakeHost::default()
        .serving(COVER, Ok(plain([200, 30, 40])))
        .serving(OTHER, Ok(picture(2, 544, 544)));
    let dir = tempfile::tempdir().unwrap();
    // Room for the other picture's large thumbnail and no more.
    let cache = cache_in(dir.path(), &host, &HandClock::default(), 40 * 1024);
    cache.get(COVER, Size::Small).await.unwrap();
    cache.color(COVER).await.unwrap();
    let colors = |dir: &std::path::Path| {
        std::fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "color")
            })
            .count()
    };
    assert_eq!(colors(dir.path()), 1);

    cache.get(OTHER, Size::Large).await.unwrap();

    assert_eq!(colors(dir.path()), 0);
}

#[tokio::test]
async fn a_picture_whose_callers_all_leave_is_not_left_in_flight() {
    let host = FakeHost::default().serving(COVER, Ok(picture(9, 544, 544)));
    let (_dir, cache) = open(&host);
    let cache = Arc::new(cache);
    host.hold(true);
    let callers: Vec<_> = (0..4)
        .map(|_| {
            let cache = Arc::clone(&cache);
            tokio::spawn(async move { cache.get(COVER, Size::Small).await })
        })
        .collect();
    while host.asked().is_empty() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(lock(&cache.inflight).len(), 1);

    for caller in &callers {
        caller.abort();
    }
    for caller in callers {
        assert!(caller.await.unwrap_err().is_cancelled());
    }

    assert_eq!(lock(&cache.inflight).len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thirty_two_callers_of_one_cover_share_its_fetch_and_its_color() {
    const CALLERS: usize = 32;
    let host = FakeHost::default().serving(COVER, Ok(plain([200, 30, 30])));
    let (dir, cache) = open(&host);
    let cache = Arc::new(cache);
    let get = |size| {
        let cache = Arc::clone(&cache);
        tokio::spawn(async move { cache.get(COVER, size).await.map(|_| ()) })
    };

    // The first caller is under way before the others come, and stays.
    host.hold(true);
    let mut pictures = vec![get(Size::Small)];
    while host.asked().is_empty() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    pictures.extend((1..CALLERS).map(|n| get(Size::ALL[n % 2])));
    tokio::time::sleep(Duration::from_millis(100)).await;
    for caller in pictures.iter().skip(1).step_by(2) {
        caller.abort();
    }
    host.hold(false);
    for (n, caller) in pictures.into_iter().enumerate() {
        match caller.await {
            Ok(outcome) => assert_eq!(outcome, Ok(()), "caller {n}"),
            Err(gone) => assert!(gone.is_cancelled() && n % 2 == 1, "caller {n}"),
        }
    }
    assert_eq!(host.asked().len(), 1);
    assert_eq!(lock(&cache.inflight).len(), 0);

    let start = Arc::new(tokio::sync::Barrier::new(CALLERS + 1));
    let colors: Vec<_> = (0..CALLERS)
        .map(|_| {
            let (cache, start) = (Arc::clone(&cache), Arc::clone(&start));
            tokio::spawn(async move {
                start.wait().await;
                cache.color(COVER).await
            })
        })
        .collect();
    start.wait().await;
    for caller in colors.iter().skip(1).step_by(2) {
        caller.abort();
    }
    for (n, caller) in colors.into_iter().enumerate() {
        match caller.await {
            Ok(outcome) => assert!(matches!(outcome, Ok(Some(_))), "caller {n}: {outcome:?}"),
            Err(gone) => assert!(gone.is_cancelled() && n % 2 == 1, "caller {n}"),
        }
    }
    assert!(cache.color(COVER).await.unwrap().is_some());
    assert!(cache.colors_made() <= 1, "{}", cache.colors_made());
    assert_eq!(lock(&cache.colors).len(), 0);
    let unfinished = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|entry| {
            let path = entry.as_ref().unwrap().path();
            path.extension().is_some_and(|x| x == "tmp")
        })
        .count();
    assert_eq!(unfinished, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thirty_two_callers_for_a_color_not_yet_taken_take_it_once() {
    let host = FakeHost::default().serving(COVER, Ok(plain([30, 200, 30])));
    let (_dir, cache) = open(&host);
    let cache = Arc::new(cache);
    cache.get(COVER, Size::Small).await.unwrap();

    let start = Arc::new(tokio::sync::Barrier::new(32));
    let callers: Vec<_> = (0..32)
        .map(|_| {
            let (cache, start) = (Arc::clone(&cache), Arc::clone(&start));
            tokio::spawn(async move {
                start.wait().await;
                cache.color(COVER).await
            })
        })
        .collect();
    for caller in callers {
        let outcome = caller.await.unwrap();
        assert!(matches!(outcome, Ok(Some(_))), "{outcome:?}");
    }

    assert_eq!(cache.colors_made(), 1);
}

const GOOGLE: &str = "https://lh3.googleusercontent.com/abc=w544-h544-l90-rj";
const GOOGLE_FULL: &str = "https://lh3.googleusercontent.com/abc=w800-h800-l90-rj";
const SOUNDCLOUD: &str = "https://i1.sndcdn.com/artworks-000-large.jpg";
const SOUNDCLOUD_FULL: &str = "https://i1.sndcdn.com/artworks-000-t500x500.jpg";

#[tokio::test]
async fn thumbnails_never_fetch_or_keep_the_full_size() {
    let host = FakeHost::default()
        .serving(GOOGLE, Ok(picture(6, 544, 544)))
        .serving(GOOGLE_FULL, Ok(picture(6, 800, 800)));
    let (dir, cache) = open(&host);

    cache.get(GOOGLE, Size::Small).await.unwrap();
    cache.get(GOOGLE, Size::Large).await.unwrap();

    assert_eq!(host.asked(), vec![GOOGLE.to_owned()]);
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|name| !name.contains("-800")), "{names:?}");
}

#[tokio::test]
async fn the_full_size_is_fetched_lazily_from_the_upgraded_address() {
    let host = FakeHost::default()
        .serving(GOOGLE, Ok(picture(7, 544, 544)))
        .serving(GOOGLE_FULL, Ok(picture(7, 1_000, 1_000)));
    let (_dir, cache) = open(&host);

    let full = cache.get(GOOGLE, Size::Full).await.unwrap();

    assert_eq!(dimensions(&full), (800, 800));
    assert_eq!(host.asked(), vec![GOOGLE_FULL.to_owned()]);
    // Kept: asking again is served from disk.
    cache.get(GOOGLE, Size::Full).await.unwrap();
    assert_eq!(host.asked().len(), 1);
}

#[tokio::test]
async fn the_full_size_falls_back_to_the_original_address_when_the_upgrade_fails() {
    let host = FakeHost::default().serving(GOOGLE, Ok(picture(8, 544, 544)));
    let (_dir, cache) = open(&host);

    let full = cache.get(GOOGLE, Size::Full).await.unwrap();

    // Never stretched past what the source holds.
    assert_eq!(dimensions(&full), (544, 544));
    assert_eq!(
        host.asked(),
        vec![GOOGLE_FULL.to_owned(), GOOGLE.to_owned()]
    );
}

#[tokio::test]
async fn a_soundcloud_cover_is_upgraded_for_the_full_size() {
    let host = FakeHost::default().serving(SOUNDCLOUD_FULL, Ok(picture(9, 500, 500)));
    let (_dir, cache) = open(&host);

    let full = cache.get(SOUNDCLOUD, Size::Full).await.unwrap();

    assert_eq!(dimensions(&full), (500, 500));
    assert_eq!(host.asked(), vec![SOUNDCLOUD_FULL.to_owned()]);
}

#[tokio::test]
async fn a_source_that_is_not_upgraded_keeps_its_own_size_and_is_cut_square() {
    // Spotify covers are 640 on a side.
    let spotify = "https://i.scdn.co/image/abc";
    let host = FakeHost::default()
        .serving(spotify, Ok(picture(10, 640, 640)))
        .serving(COVER, Ok(picture(11, 1_200, 900)));
    let (_dir, cache) = open(&host);

    let kept = cache.get(spotify, Size::Full).await.unwrap();
    let wide = cache.get(COVER, Size::Full).await.unwrap();

    assert_eq!(dimensions(&kept), (640, 640));
    assert_eq!(dimensions(&wide), (800, 800));
    assert_eq!(host.asked(), vec![spotify.to_owned(), COVER.to_owned()]);
}

#[tokio::test]
async fn a_failed_full_size_does_not_block_the_thumbnails() {
    let host = FakeHost::default().serving(GOOGLE, Ok(b"not an image".to_vec()));
    let (_dir, cache) = open(&host);
    assert!(matches!(
        cache.get(GOOGLE, Size::Full).await,
        Err(ArtError::Fetch(_) | ArtError::Decode(_))
    ));
    assert_eq!(
        cache.get(GOOGLE, Size::Full).await,
        Err(ArtError::RecentlyFailed)
    );

    // The picture is good after all: the thumbnails are not held back.
    let _ = host.clone().serving(GOOGLE, Ok(picture(12, 544, 544)));
    assert!(cache.get(GOOGLE, Size::Small).await.is_ok());
}

#[tokio::test]
async fn the_full_size_counts_against_the_disk_cap() {
    let covers: Vec<String> = (0..3)
        .map(|n| format!("https://i.scdn.co/image/cover{n}"))
        .collect();
    let mut host = FakeHost::default();
    for (n, cover) in covers.iter().enumerate() {
        host = host.serving(cover, Ok(picture(u8::try_from(n).unwrap(), 700, 700)));
    }
    let measure = tempfile::tempdir().unwrap();
    let probe = cache_in(
        measure.path(),
        &host,
        &HandClock::default(),
        CACHE_CAP_BYTES,
    );
    probe.get(&covers[0], Size::Full).await.unwrap();
    let one = bytes_on_disk(measure.path());
    let cap = one * 3 / 2;

    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path(), &host, &HandClock::default(), cap);
    for cover in &covers {
        cache.get(cover, Size::Full).await.unwrap();
    }

    assert!(bytes_on_disk(dir.path()) <= cap);
    host.asked.lock().unwrap().clear();
    cache.get(&covers[2], Size::Full).await.unwrap();
    assert_eq!(host.asked(), Vec::<String>::new());
    cache.get(&covers[0], Size::Full).await.unwrap();
    assert_eq!(host.asked(), vec![covers[0].clone()]);
}

fn numbered(n: u8) -> String {
    format!("https://i.ytimg.com/vi/cover{n}/hq720.jpg")
}

/// A cache over an image host that serves covers 0 to `count` and answers none
/// of them until it is let go.
fn held_covers(
    count: u8,
) -> (
    FakeHost,
    tempfile::TempDir,
    Arc<ArtCache<FakeHost, HandClock>>,
) {
    let host = (0..count).fold(FakeHost::default(), |host, n| {
        host.serving(&numbered(n), Ok(picture(n, 96, 96)))
    });
    host.hold(true);
    let (dir, cache) = open(&host);
    (host, dir, Arc::new(cache))
}

type Caller = tokio::task::JoinHandle<Result<(), ArtError>>;

/// Asks for cover `n` and returns once the request has its share in the fetch,
/// so requests reach the fetch slots in the order of these calls. That needs the
/// one-thread runtime and a host that is still holding its answers.
async fn ask(cache: &Arc<ArtCache<FakeHost, HandClock>>, n: u8) -> Caller {
    let shares = || -> usize {
        let inflight = lock(&cache.inflight);
        inflight
            .values()
            .map(|cell| Arc::strong_count(cell) - 1)
            .sum()
    };
    let before = shares();
    let cache_for_task = Arc::clone(cache);
    let caller = tokio::spawn(async move {
        let got = cache_for_task.get(&numbered(n), Size::Small).await;
        got.map(|_| ())
    });
    while shares() == before {
        tokio::task::yield_now().await;
    }
    caller
}

/// Waits for every caller, and fails rather than hangs if one is never served.
async fn all_served(callers: impl IntoIterator<Item = Caller>) {
    for caller in callers {
        let outcome = tokio::time::timeout(Duration::from_secs(20), caller)
            .await
            .expect("a caller was never given a fetch slot");
        assert_eq!(outcome.unwrap(), Ok(()));
    }
}

#[tokio::test]
async fn the_newest_waiting_cover_gets_the_next_fetch_slot() {
    let (host, _dir, cache) = held_covers(8);
    let mut callers = Vec::new();
    for n in 0..8 {
        callers.push(ask(&cache, n).await);
    }
    // Three at once and no more.
    assert_eq!(host.asked(), [0, 1, 2].map(numbered));

    host.hold(false);
    all_served(callers).await;

    assert_eq!(host.asked(), [0, 1, 2, 7, 6, 5, 4, 3].map(numbered));
}

#[tokio::test]
async fn a_cover_asked_for_again_while_it_waits_counts_as_new() {
    let (host, _dir, cache) = held_covers(6);
    let mut callers = Vec::new();
    for n in [0, 1, 2, 3, 4, 5, 3] {
        callers.push(ask(&cache, n).await);
    }

    host.hold(false);
    all_served(callers).await;

    // Still one fetch for the two who asked for cover 3.
    assert_eq!(host.asked(), [0, 1, 2, 3, 5, 4].map(numbered));
}

#[tokio::test]
async fn callers_that_leave_while_waiting_take_no_fetch_slot_with_them() {
    let (host, _dir, cache) = held_covers(9);
    let mut callers = Vec::new();
    for n in 0..6 {
        callers.push(ask(&cache, n).await);
    }
    for gone in callers.split_off(3) {
        gone.abort();
        assert!(gone.await.unwrap_err().is_cancelled());
    }
    host.hold(false);
    all_served(callers).await;

    // None of those gone was fetched, and all three slots are still there.
    host.hold(true);
    let mut later = Vec::new();
    for n in 6..9 {
        later.push(ask(&cache, n).await);
    }
    assert_eq!(host.asked(), [0, 1, 2, 6, 7, 8].map(numbered));
    host.hold(false);
    all_served(later).await;
}

#[tokio::test]
async fn a_waiting_cover_whose_first_caller_leaves_is_fetched_for_the_next() {
    let (host, _dir, cache) = held_covers(4);
    let mut callers = Vec::new();
    for n in 0..4 {
        callers.push(ask(&cache, n).await);
    }
    let first = callers.pop().unwrap();
    callers.push(ask(&cache, 3).await);
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());

    host.hold(false);
    all_served(callers).await;

    assert_eq!(host.asked(), [0, 1, 2, 3].map(numbered));
}
