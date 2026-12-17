//! Streams kept in the library, so they outlive the app.

use std::sync::Arc;

use super::StreamInfo;
use crate::catalog::{SourceKind, SourceRef};
use crate::library::Library;

/// The library as the resolver uses it. Every failure ends as "nothing kept":
/// playback never waits on it, and no reason is passed on, because an error
/// could quote what the file holds.
#[derive(Clone)]
pub(super) struct Kept {
    library: Arc<Library>,
}

fn youtube(video: &str) -> SourceRef {
    SourceRef {
        kind: SourceKind::YouTube,
        id: video.to_owned(),
    }
}

impl Kept {
    pub fn new(library: Arc<Library>) -> Self {
        Self { library }
    }

    /// The stream of `video` kept for `login`, with `needed_ms` still ahead of it.
    pub fn load(&self, login: &str, video: &str, needed_ms: u64) -> Option<StreamInfo> {
        let stored = self
            .library
            .stream(login, &youtube(video), needed_ms)
            .ok()??;
        StreamInfo::from_stored(stored)
    }

    pub fn save(&self, login: &str, video: &str, stream: &StreamInfo) {
        if let Some(stored) = stream.to_stored() {
            // Nothing to do if it fails: the stream is resolved again later.
            let _ = self.library.keep_stream(login, &youtube(video), &stored);
        }
    }

    /// A failure is logged, without its reason: the dead stream would be
    /// served again.
    pub fn forget(&self, video: &str) {
        let forgotten = off_the_workers(|| self.library.forget_stream(&youtube(video)));
        if forgotten.is_err() {
            tracing::warn!("could not forget a stored stream; it may be served again");
        }
    }

    pub fn clear(&self) {
        if off_the_workers(|| self.library.forget_streams()).is_err() {
            tracing::warn!("could not forget the stored streams");
        }
    }
}

/// Runs `work`, which may wait for the database, so that an async worker it is
/// called on hands its other tasks on meanwhile. It is done on return: a stream
/// that is forgotten must not be read again by the next resolve.
fn off_the_workers<R>(work: impl FnOnce() -> R) -> R {
    use tokio::runtime::{Handle, RuntimeFlavor};
    match Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(work)
        }
        _ => work(),
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Mutex;

    use tracing_subscriber::fmt::MakeWriter;

    use super::*;
    use crate::library::testing::library_at;

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Lines {
        type Writer = Self;

        fn make_writer(&'a self) -> Self {
            self.clone()
        }
    }

    fn logged(work: impl FnOnce()) -> String {
        let lines = Lines::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(lines.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, work);
        let bytes = lines.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn a_stream_that_cannot_be_forgotten_is_logged_without_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let kept = Kept::new(Arc::new(library_at(&path).0));

        assert_eq!(logged(|| kept.forget("markervideo")), "");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE streams")
            .unwrap();
        let one = logged(|| kept.forget("markervideo"));
        let all = logged(|| kept.clear());

        assert!(one.contains("could not forget a stored stream"), "{one}");
        assert!(all.contains("could not forget the stored streams"), "{all}");
        assert!(!one.contains("markervideo"), "{one}");
    }
}
