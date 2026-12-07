//! Keeps a loop that runs for as long as the app does alive across a panic in
//! one of its steps. The panic hook has logged it by the time it is caught
//! here: what is left to the loop is to tell the user once and carry on.

use std::any::Any;
use std::future::{Future, poll_fn};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::task::Poll;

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

#[cfg(test)]
mod tests {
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

    #[tokio::test]
    async fn the_caller_goes_on_after_a_caught_panic() {
        let first: Result<(), Panic> = caught(async { panic!("the step fell over") }).await;
        let second = caught(async { 3 }).await;

        assert!(first.is_err());
        assert_eq!(second.ok(), Some(3));
    }
}
