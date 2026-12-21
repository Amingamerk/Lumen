//! Keeps a loop that runs for as long as the app does alive across a panic in
//! one of its steps. The panic hook has logged it by the time it is caught
//! here: what is left to the loop is to tell the user once and carry on. A task
//! that somebody waits for is kept from ending without an answer the same way.

use std::any::Any;
use std::future::{Future, poll_fn};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::task::Poll;
use std::time::Duration;

/// How long a loop that panicked waits before it runs again, so that one which
/// panics at once does not spin.
const RESTART_AFTER: Duration = Duration::from_secs(1);

/// What a panic carries.
pub type Panic = Box<dyn Any + Send>;

/// Runs `step` to its end, or to the panic that ends it. A step that has
/// panicked is dropped and never polled again.
pub async fn caught<F: Future>(step: F) -> Result<F::Output, Panic> {
    let mut step = Box::pin(step);
    poll_fn(
        |cx| match catch_unwind(AssertUnwindSafe(|| step.as_mut().poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(output)) => Poll::Ready(Ok(output)),
            Err(panic) => Poll::Ready(Err(panic)),
        },
    )
    .await
}

/// Keeps a loop that lasts as long as the app running. `run` makes one run of
/// the loop: after a run that panicked the next one is made, and a run that
/// ends by itself ends this too. What must outlive a panic is kept outside the
/// run.
pub async fn supervised<F: Future<Output = ()>>(name: &'static str, mut run: impl FnMut() -> F) {
    while caught(run()).await.is_err() {
        tracing::error!("{name} panicked and runs again");
        tokio::time::sleep(RESTART_AFTER).await;
    }
}

/// Runs a task that somebody waits for. If it panics, `on_panic` puts that wait
/// to rest, as by giving up its ticket, and there is no output.
pub async fn finishing<F: Future>(on_panic: impl FnOnce(), task: F) -> Option<F::Output> {
    match caught(task).await {
        Ok(output) => Some(output),
        Err(_) => {
            // This may fall over too. The hook has logged both.
            let _ = catch_unwind(AssertUnwindSafe(on_panic));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tokio::task::yield_now;

    use super::*;

    #[tokio::test]
    async fn a_step_that_ends_gives_its_output() {
        let output = caught(async {
            yield_now().await;
            7
        })
        .await;

        assert_eq!(output.ok(), Some(7));
    }

    #[tokio::test]
    async fn a_panic_before_the_first_wait_is_caught() {
        let output: Result<(), Panic> = caught(async { panic!("the step fell over") }).await;

        let panic = output.unwrap_err();
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"the step fell over"));
    }

    #[tokio::test]
    async fn a_panic_after_a_wait_is_caught() {
        let output: Result<(), Panic> = caught(async {
            yield_now().await;
            panic!("the step fell over late")
        })
        .await;

        assert!(output.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_supervised_loop_runs_again_after_a_panic_and_ends_by_itself() {
        let runs = Cell::new(0);
        let runs = &runs;

        supervised("test", || async move {
            runs.set(runs.get() + 1);
            yield_now().await;
            assert!(runs.get() > 2, "the run fell over");
        })
        .await;

        assert_eq!(runs.get(), 3);
    }

    #[tokio::test]
    async fn a_task_that_panics_is_put_to_rest() {
        let rested = Cell::new(false);

        let output: Option<()> = finishing(|| rested.set(true), async {
            yield_now().await;
            panic!("the task fell over")
        })
        .await;

        assert_eq!(output, None);
        assert!(rested.get());
    }

    #[tokio::test]
    async fn a_task_that_ends_needs_no_putting_to_rest() {
        let output = finishing(|| panic!("nothing fell over"), async { 7 }).await;

        assert_eq!(output, Some(7));
    }

    #[tokio::test]
    async fn the_caller_goes_on_after_a_caught_panic() {
        let first: Result<(), Panic> = caught(async { panic!("the step fell over") }).await;
        let second = caught(async { 3 }).await;

        assert!(first.is_err());
        assert_eq!(second.ok(), Some(3));
    }
}
