//! Artwork: thumbnails fetched once, resized, kept on disk and served to the
//! webview through `lumen://art/...`. The webview only ever sees those
//! addresses; the remote ones stay here.

mod color;
mod disk;
mod fetch;
mod host;
mod request;
mod resize;
mod turns;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{OnceCell, watch};

pub use fetch::{Fetch, FetchError, HttpFetch};
pub use host::allowed as allowed_address;
pub use request::parse as parse_request;

/// How much artwork stays on disk. The oldest goes first.
pub const CACHE_CAP_BYTES: u64 = 160 * 1024 * 1024;

/// The pictures Lumen shows, as pixels on a side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// A row or the player bar.
    Small,
    /// A card or the head of a page.
    Large,
    /// The big picture of Now Playing. Never made with the others: fetched only
    /// when asked for, so lists and cards never hold an 800 px file.
    Full,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Large, Size::Full];
    /// The sizes made together from one fetch.
    pub const THUMBNAILS: [Size; 2] = [Size::Small, Size::Large];

    pub fn px(self) -> u32 {
        match self {
            Self::Small => 64,
            Self::Large => 300,
            Self::Full => 800,
        }
    }

    /// Exactly the text a protocol path holds.
    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.name() == name)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Small => "64",
            Self::Large => "300",
            Self::Full => "800",
        }
    }
}

/// Why a picture could not be had.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArtError {
    #[error("artwork is not fetched from that address")]
    NotAllowed,
    #[error("the image host asked Lumen to wait")]
    BackedOff,
    #[error("this picture failed a moment ago")]
    RecentlyFailed,
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("the picture could not be read: {0}")]
    Decode(String),
    #[error("the picture could not be kept: {0}")]
    Disk(String),
}

/// Time as artwork needs it. A seam so tests move it by hand.
pub trait Clock: Send + Sync + 'static {
    /// Time since some fixed point.
    fn now(&self) -> Duration;
    /// A varying number of milliseconds, to spread out waits.
    fn jitter_ms(&self) -> u64;
}

#[derive(Debug)]
pub struct SystemClock(std::time::Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn jitter_ms(&self) -> u64 {
        u64::from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.subsec_nanos()),
        ) % 1_000
    }
}

/// How many pictures are fetched and resized at once.
const CONCURRENCY: usize = 3;
/// The first wait after the image host refuses, doubled on each refusal.
const FIRST_BACKOFF: Duration = Duration::from_secs(30);
/// Where the doubling stops.
const LONGEST_BACKOFF: Duration = Duration::from_secs(15 * 60);
/// The most of a `Retry-After` that is kept.
const LONGEST_ASKED_BACKOFF: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a picture that failed is left alone.
const RETRY_FAILED_AFTER: Duration = Duration::from_secs(10 * 60);
/// How many failures are remembered; a full list is forgotten at once.
const MAX_FAILURES: usize = 2_048;

/// Fetches, resizes and keeps artwork. It has its own limits: the account gate
/// is for the account, and image requests carry no session.
pub struct ArtCache<F, C = SystemClock> {
    fetcher: F,
    clock: C,
    disk: Arc<disk::Disk>,
    /// Bounds the pictures fetched and resized at once, newest request first.
    turns: turns::Turns,
    /// Callers waiting for the same picture share one fetch.
    inflight: Mutex<HashMap<String, Arc<Made>>>,
    /// Callers waiting for the same color share one look at the thumbnail.
    colors: Arc<Mutex<HashMap<String, Colored>>>,
    /// When the image host refused, and how often in a row.
    backoff: Mutex<Backoff>,
    /// Pictures that failed, and when they may be tried again.
    failed: Mutex<HashMap<String, Duration>>,
    /// How many colors were taken from pictures, so tests see the cache work.
    colors_made: Arc<std::sync::atomic::AtomicUsize>,
}

/// What one fetch came to; every caller waiting for it reads the same.
type Made = OnceCell<Result<(), ArtError>>;

/// What one look for a color came to. Driven by a single blocking task so
/// aborting one caller never starts a duplicate disk write.
type Colored = watch::Receiver<Option<Result<Option<String>, ArtError>>>;

/// One caller's share in the work under `key`. When the work is done, or the
/// last caller has left, also by being dropped, the entry goes.
struct Flight<'a, V> {
    map: &'a Mutex<HashMap<String, Arc<OnceCell<V>>>>,
    key: &'a str,
    /// Taken only as the share ends.
    cell: Option<Arc<OnceCell<V>>>,
}

impl<'a, V> Flight<'a, V> {
    fn join(map: &'a Mutex<HashMap<String, Arc<OnceCell<V>>>>, key: &'a str) -> Self {
        let cell = Arc::clone(lock(map).entry(key.to_owned()).or_default());
        Self {
            map,
            key,
            cell: Some(cell),
        }
    }

    fn cell(&self) -> &OnceCell<V> {
        self.cell.as_deref().expect("held until the share ends")
    }
}

impl<V> Drop for Flight<'_, V> {
    fn drop(&mut self) {
        // The share is given up under the lock, so of two callers leaving at
        // once, one sees that it is the last.
        let mut map = lock(self.map);
        let Some(cell) = self.cell.take() else {
            return;
        };
        let ends = map.get(self.key).is_some_and(|kept| {
            // Two: the map's and this caller's.
            Arc::ptr_eq(kept, &cell) && (cell.initialized() || Arc::strong_count(&cell) == 2)
        });
        if ends {
            map.remove(self.key);
        }
        drop(cell);
    }
}

#[derive(Debug, Default)]
struct Backoff {
    until: Duration,
    refusals: u32,
}

impl<F: Fetch, C: Clock> ArtCache<F, C> {
    /// Opens the cache in `dir`, keeping at most `cap` bytes there.
    pub fn open(fetcher: F, clock: C, dir: PathBuf, cap: u64) -> Result<Self, ArtError> {
        let disk = disk::Disk::open(dir, cap).map_err(|e| ArtError::Disk(e.to_string()))?;
        Ok(Self {
            fetcher,
            clock,
            disk: Arc::new(disk),
            turns: turns::Turns::new(CONCURRENCY),
            inflight: Mutex::default(),
            colors: Arc::default(),
            backoff: Mutex::default(),
            failed: Mutex::default(),
            colors_made: Arc::default(),
        })
    }

    /// The JPEG of the picture at `address`, `size` pixels on a side.
    pub async fn get(&self, address: &str, size: Size) -> Result<Vec<u8>, ArtError> {
        // First of all: nothing off the allowlist goes any further.
        let url = host::allowed(address).ok_or(ArtError::NotAllowed)?;
        let key = key(&url);
        if let Some(kept) = self.read(&key, size).await {
            return Ok(kept);
        }
        let failure_key = work_key(&key, size);
        self.recently_failed(&failure_key)?;

        // The full size is its own piece of work: it is fetched from another
        // address, and its failure must not hold the thumbnails back.
        let work = failure_key;
        let flight = Flight::join(&self.inflight, &work);
        // Joining a fetch that waits for its turn makes it the newest again.
        self.turns.renew(&work);
        let made = flight.cell().get_or_init(|| self.produce(url, &key, size));
        let outcome = made.await.clone();
        drop(flight);
        outcome?;
        self.read(&key, size)
            .await
            .ok_or_else(|| ArtError::Disk("the picture was dropped as it was made".to_owned()))
    }

    /// Like [`ArtCache::get`], as the file the picture is kept in.
    pub async fn file(&self, address: &str, size: Size) -> Result<PathBuf, ArtError> {
        self.get(address, size).await?;
        let url = host::allowed(address).ok_or(ArtError::NotAllowed)?;
        Ok(self.disk.path(&key(&url), size))
    }

    /// The dominant color of the picture at `address` as `#rrggbb`, or `None`
    /// when it has none worth showing or its thumbnail is not fetched yet. It
    /// never fetches: it is taken once from the small thumbnail on disk and
    /// kept next to it.
    pub async fn color(&self, address: &str) -> Result<Option<String>, ArtError> {
        let url = host::allowed(address).ok_or(ArtError::NotAllowed)?;
        let key = key(&url);
        let mut rx = {
            let mut map = lock(&self.colors);
            if let Some(existing) = map.get(&key) {
                existing.clone()
            } else {
                let (tx, rx) = watch::channel(None);
                map.insert(key.clone(), rx.clone());
                let disk = Arc::clone(&self.disk);
                let colors = Arc::clone(&self.colors);
                let colors_made = Arc::clone(&self.colors_made);
                let task_key = key.clone();
                tokio::task::spawn_blocking(move || {
                    struct Clear<'a> {
                        map: &'a Mutex<HashMap<String, Colored>>,
                        key: &'a str,
                    }
                    impl Drop for Clear<'_> {
                        fn drop(&mut self) {
                            lock(self.map).remove(self.key);
                        }
                    }
                    let clear = Clear {
                        map: &colors,
                        key: &task_key,
                    };
                    let result = take_color_sync(&disk, &task_key, &colors_made);
                    drop(clear);
                    let _ = tx.send(Some(result));
                });
                rx
            }
        };
        loop {
            if let Some(result) = rx.borrow().as_ref() {
                return result.clone();
            }
            if rx.changed().await.is_err() {
                return Err(ArtError::Decode("the work was cut short".to_owned()));
            }
        }
    }

    #[cfg(test)]
    fn colors_made(&self) -> usize {
        self.colors_made.load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn read(&self, key: &str, size: Size) -> Option<Vec<u8>> {
        let (disk, key) = (Arc::clone(&self.disk), key.to_owned());
        tokio::task::spawn_blocking(move || disk.read(&key, size))
            .await
            .ok()?
    }

    /// Fetches the picture and keeps both its thumbnails, or only the full size
    /// when that is asked for. One run serves everyone waiting for it.
    async fn produce(&self, url: reqwest::Url, key: &str, size: Size) -> Result<(), ArtError> {
        let work = work_key(key, size);
        let Some(_turn) = self.turns.take(&work).await else {
            return Err(ArtError::Disk("artwork is shutting down".to_owned()));
        };
        // Checked after the wait for a turn, so a refusal seen meanwhile counts.
        self.check_backoff()?;
        let result = if size == Size::Full {
            self.fetch_and_keep_full(url, key).await
        } else {
            self.fetch_and_keep(url, key).await
        };
        match &result {
            Ok(()) => lock(&self.backoff).refusals = 0,
            Err(ArtError::Fetch(FetchError::RateLimited { retry_after })) => {
                self.back_off(*retry_after);
            }
            // No fault of the picture: try again whenever it is asked for.
            Err(ArtError::Fetch(FetchError::Network) | ArtError::BackedOff) => {}
            Err(_) => self.remember_failure(&work),
        }
        result
    }

    async fn fetch_and_keep(&self, url: reqwest::Url, key: &str) -> Result<(), ArtError> {
        let source = self.fetcher.get(url).await?;
        let (disk, key) = (Arc::clone(&self.disk), key.to_owned());
        // Decoding, resizing and writing are heavy: not on the async threads.
        tokio::task::spawn_blocking(move || {
            for (size, jpeg) in resize::thumbnails(&source)? {
                disk.write(&key, size, &jpeg)
                    .map_err(|error| ArtError::Disk(error.to_string()))?;
            }
            Ok(())
        })
        .await
        .map_err(|_| ArtError::Decode("the work was cut short".to_owned()))?
    }

    /// Fetches the picture from its bigger address, if it has one, and from the
    /// original if that fails, and keeps its full size.
    async fn fetch_and_keep_full(&self, url: reqwest::Url, key: &str) -> Result<(), ArtError> {
        let source = match host::upgraded(&url) {
            Some(bigger) => match self.fetcher.get(bigger).await {
                Ok(source) => source,
                // The host asked Lumen to wait: no second request now.
                Err(error @ FetchError::RateLimited { .. }) => return Err(error.into()),
                Err(_) => self.fetcher.get(url).await?,
            },
            None => self.fetcher.get(url).await?,
        };
        let (disk, key) = (Arc::clone(&self.disk), key.to_owned());
        tokio::task::spawn_blocking(move || {
            let jpeg = resize::full(&source)?;
            drop(source);
            disk.write(&key, Size::Full, &jpeg)
                .map_err(|error| ArtError::Disk(error.to_string()))
        })
        .await
        .map_err(|_| ArtError::Decode("the work was cut short".to_owned()))?
    }

    fn check_backoff(&self) -> Result<(), ArtError> {
        if self.clock.now() < lock(&self.backoff).until {
            return Err(ArtError::BackedOff);
        }
        Ok(())
    }

    /// The image host said 429: wait the longer of what it asks and a wait
    /// that doubles each time it refuses in a row, and a little more at random.
    /// A wait already running is never cut short.
    fn back_off(&self, retry_after: Option<Duration>) {
        let mut backoff = lock(&self.backoff);
        backoff.refusals = backoff.refusals.saturating_add(1);
        let doubled = FIRST_BACKOFF
            .saturating_mul(1 << (backoff.refusals - 1).min(10))
            .min(LONGEST_BACKOFF);
        let asked = retry_after.unwrap_or_default().min(LONGEST_ASKED_BACKOFF);
        let until =
            self.clock.now() + doubled.max(asked) + Duration::from_millis(self.clock.jitter_ms());
        backoff.until = backoff.until.max(until);
    }

    fn remember_failure(&self, key: &str) {
        let mut failed = lock(&self.failed);
        if failed.len() >= MAX_FAILURES {
            failed.clear();
        }
        failed.insert(key.to_owned(), self.clock.now() + RETRY_FAILED_AFTER);
    }

    fn recently_failed(&self, key: &str) -> Result<(), ArtError> {
        let mut failed = lock(&self.failed);
        match failed.get(key) {
            Some(retry_at) if self.clock.now() < *retry_at => Err(ArtError::RecentlyFailed),
            Some(_) => {
                failed.remove(key);
                Ok(())
            }
            None => Ok(()),
        }
    }
}

/// Reads the kept color, or takes it from the small thumbnail and keeps it.
/// One run serves everyone waiting for it.
fn take_color_sync(
    disk: &disk::Disk,
    key: &str,
    colors_made: &std::sync::atomic::AtomicUsize,
) -> Result<Option<String>, ArtError> {
    if let Some(kept) = disk.read_color(key) {
        return Ok(kept);
    }
    let Some(thumbnail) = disk.read(key, Size::Small) else {
        return Ok(None);
    };
    let color = color::dominant(&thumbnail);
    drop(thumbnail);
    disk.write_color(key, color.as_deref())
        .map_err(|error| ArtError::Disk(error.to_string()))?;
    colors_made.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Ok(color)
}

/// Names the work for one size: the thumbnails are made together, the full size
/// apart, so a failure of one is not held against the other.
fn work_key(key: &str, size: Size) -> String {
    if size == Size::Full {
        format!("{key}-{}", size.name())
    } else {
        key.to_owned()
    }
}

/// Names a picture on disk: the digest of its address.
fn key(url: &reqwest::Url) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(url.as_str())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
