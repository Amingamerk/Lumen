//! How long each part of the start took, as one line in the log. The names are
//! fixed words in the code, so the line holds nothing about the user.

use std::fmt::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::sync::lock;

/// The window is shown.
pub const WINDOW: &str = "window";
/// The frontend has asked for its first state.
pub const CONNECTED: &str = "connected";
/// Home's first content has been answered.
pub const HOME: &str = "home";

/// The marks that only come once the app runs; the line waits for all of them.
const AWAITED: [&str; 3] = [WINDOW, CONNECTED, HOME];

/// Collects the marks of one start. Clones share them.
#[derive(Clone)]
pub struct StartTimer {
    started: Instant,
    marks: Arc<Mutex<Marks>>,
}

#[derive(Default)]
struct Marks {
    taken: Vec<(&'static str, Duration)>,
    written: bool,
}

impl Marks {
    fn has(&self, name: &str) -> bool {
        self.taken.iter().any(|(taken, _)| *taken == name)
    }

    /// The line, the one time it is asked for with something to say.
    fn line(&mut self) -> Option<String> {
        if self.written || self.taken.is_empty() {
            return None;
        }
        self.written = true;
        let mut line = String::from("start ms:");
        for (name, at) in &self.taken {
            // Writing to a String cannot fail.
            let _ = write!(line, " {name}={}", at.as_millis());
        }
        for name in AWAITED {
            if !self.has(name) {
                let _ = write!(line, " {name}=-");
            }
        }
        Some(line)
    }
}

impl StartTimer {
    /// A timer for the start that began at `started`.
    pub fn new(started: Instant) -> Self {
        Self {
            started,
            marks: Arc::default(),
        }
    }

    /// Notes that `name` was reached now, and writes the line if that was the
    /// last one it waited for. Only the first mark of a name counts.
    pub fn mark(&self, name: &'static str) {
        if let Some(line) = self.record(name, self.started.elapsed()) {
            tracing::info!("{line}");
        }
    }

    /// Writes the line with what there is, if it was not written: for a start
    /// that ends before the last mark.
    pub fn finish(&self) {
        if let Some(line) = self.take() {
            tracing::info!("{line}");
        }
    }

    fn record(&self, name: &'static str, at: Duration) -> Option<String> {
        let mut marks = lock(&self.marks);
        if marks.written || marks.has(name) {
            return None;
        }
        marks.taken.push((name, at));
        if AWAITED.iter().all(|name| marks.has(name)) {
            marks.line()
        } else {
            None
        }
    }

    fn take(&self) -> Option<String> {
        lock(&self.marks).line()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn timer() -> StartTimer {
        StartTimer::new(Instant::now())
    }

    #[test]
    fn the_line_is_written_once_the_window_the_frontend_and_home_are_in() {
        let timer = timer();

        assert_eq!(timer.record("art", ms(40)), None);
        assert_eq!(timer.record(WINDOW, ms(300)), None);
        assert_eq!(timer.record("tray", ms(310)), None);
        assert_eq!(timer.record(CONNECTED, ms(700)), None);

        assert_eq!(
            timer.record(HOME, ms(900)).as_deref(),
            Some("start ms: art=40 window=300 tray=310 connected=700 home=900")
        );
    }

    #[test]
    fn home_may_answer_before_the_frontend_is_connected() {
        let timer = timer();
        timer.record(WINDOW, ms(300));
        timer.record(HOME, ms(800));

        assert_eq!(
            timer.record(CONNECTED, ms(850)).as_deref(),
            Some("start ms: window=300 home=800 connected=850")
        );
    }

    #[test]
    fn only_the_first_of_a_mark_counts() {
        let timer = timer();
        timer.record(WINDOW, ms(300));
        timer.record(CONNECTED, ms(700));
        timer.record(CONNECTED, ms(750));

        assert_eq!(
            timer.record(HOME, ms(900)).as_deref(),
            Some("start ms: window=300 connected=700 home=900")
        );
    }

    #[test]
    fn there_is_one_line_for_a_start() {
        let timer = timer();
        timer.record(WINDOW, ms(300));
        timer.record(CONNECTED, ms(700));
        timer.record(HOME, ms(900));

        assert_eq!(timer.record(HOME, ms(5_000)), None);
        assert_eq!(timer.record("later", ms(5_000)), None);
        assert_eq!(timer.take(), None);
    }

    #[test]
    fn a_start_that_ends_early_says_what_it_never_reached() {
        let timer = timer();
        timer.record("art", ms(40));
        timer.record(WINDOW, ms(300));

        assert_eq!(
            timer.take().as_deref(),
            Some("start ms: art=40 window=300 connected=- home=-")
        );
        assert_eq!(timer.take(), None);
    }

    #[test]
    fn a_run_with_no_marks_writes_nothing() {
        assert_eq!(timer().take(), None);
    }

    #[test]
    fn clones_share_the_marks() {
        let timer = timer();
        timer.clone().record(WINDOW, ms(300));
        timer.clone().record(CONNECTED, ms(700));

        assert!(timer.record(HOME, ms(900)).is_some());
    }

    #[test]
    fn a_mark_is_timed_from_the_start() {
        let timer = StartTimer::new(Instant::now() - ms(2_000));

        timer.mark("art");

        let line = timer.take().unwrap();
        let art = line.split_whitespace().find_map(|p| p.strip_prefix("art="));
        assert!(art.unwrap().parse::<u64>().unwrap() >= 2_000, "{line}");
    }
}
