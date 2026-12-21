//! The fetch slots. When all are taken, the next free one goes to the newest
//! request, so the covers on screen come before those scrolled past. Older
//! requests are served once newer ones stop coming.

use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;

use super::lock;

/// A fixed number of turns, given to the newest waiter first.
pub(super) struct Turns(Arc<Mutex<Queue>>);

struct Queue {
    free: usize,
    /// The newest last. Holds nothing while a turn is free.
    waiting: Vec<Waiter>,
}

struct Waiter {
    work: String,
    hand_over: oneshot::Sender<Turn>,
}

/// One slot, until dropped. Being its own message to a waiter, it is passed on
/// also when that waiter leaves just as it arrives.
pub(super) struct Turn(Option<Arc<Mutex<Queue>>>);

impl Turns {
    pub(super) fn new(count: usize) -> Self {
        Self(Arc::new(Mutex::new(Queue {
            free: count,
            waiting: Vec::new(),
        })))
    }

    /// Takes a free turn, or waits for one for `work`. `None` cannot happen
    /// while the queue lives, which `&self` sees to.
    pub(super) async fn take(&self, work: &str) -> Option<Turn> {
        let handed = {
            let mut queue = lock(&self.0);
            if queue.free > 0 {
                queue.free -= 1;
                return Some(Turn(Some(Arc::clone(&self.0))));
            }
            let (hand_over, handed) = oneshot::channel();
            queue.waiting.push(Waiter {
                work: work.to_owned(),
                hand_over,
            });
            handed
        };
        let mut place = Place {
            queue: &self.0,
            handed,
        };
        (&mut place.handed).await.ok()
    }

    /// `work` was asked for again: if it still waits, it counts as new.
    pub(super) fn renew(&self, work: &str) {
        let mut queue = lock(&self.0);
        if let Some(at) = queue.waiting.iter().rposition(|w| w.work == work) {
            let waiter = queue.waiting.remove(at);
            queue.waiting.push(waiter);
        }
    }
}

/// A waiter's place in the queue, given up as soon as its future is dropped.
struct Place<'a> {
    queue: &'a Mutex<Queue>,
    handed: oneshot::Receiver<Turn>,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        // Closed first, which marks the entry to remove. A turn already sent
        // stays in the channel and goes on when `handed` drops after this.
        self.handed.close();
        lock(self.queue)
            .waiting
            .retain(|w| !w.hand_over.is_closed());
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let Some(shared) = self.0.take() else {
            return;
        };
        loop {
            let next = {
                let mut queue = lock(&shared);
                let Some(next) = queue.waiting.pop() else {
                    queue.free += 1;
                    return;
                };
                next
            };
            // Sent outside the lock. A waiter that has left gives it back.
            match next.hand_over.send(Self(Some(Arc::clone(&shared)))) {
                Ok(()) => return,
                Err(mut back) => back.0 = None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::*;

    /// One step of a future, by hand, so a test can leave between two steps.
    fn step<F: Future>(future: std::pin::Pin<&mut F>) -> Poll<F::Output> {
        future.poll(&mut Context::from_waker(Waker::noop()))
    }

    fn free(turns: &Turns) -> usize {
        lock(&turns.0).free
    }

    #[test]
    fn a_waiter_that_leaves_just_as_it_is_handed_the_turn_does_not_keep_it() {
        let turns = Turns::new(1);
        let Poll::Ready(Some(held)) = step(pin!(turns.take("a"))) else {
            panic!("the only turn is free");
        };
        {
            let mut older = pin!(turns.take("b"));
            assert!(step(older.as_mut()).is_pending());
            {
                let mut newer = pin!(turns.take("c"));
                assert!(step(newer.as_mut()).is_pending());
                // Handed to the newer one, which leaves without looking.
                drop(held);
                assert_eq!(free(&turns), 0);
            }
            assert!(matches!(step(older.as_mut()), Poll::Ready(Some(_))));
        }
        assert_eq!(free(&turns), 1);
    }

    fn waiting(turns: &Turns) -> Vec<String> {
        let queue = lock(&turns.0);
        queue.waiting.iter().map(|w| w.work.clone()).collect()
    }

    #[test]
    fn waiters_that_leave_while_the_turns_are_busy_leave_nothing_behind() {
        let turns = Turns::new(1);
        let Poll::Ready(Some(_held)) = step(pin!(turns.take("a"))) else {
            panic!("the only turn is free");
        };
        let mut stays = pin!(turns.take("stays"));
        assert!(step(stays.as_mut()).is_pending());

        for n in 0..100 {
            assert!(step(pin!(turns.take(&n.to_string()))).is_pending());
        }

        assert_eq!(waiting(&turns), ["stays"]);
    }

    #[test]
    fn a_waiter_that_has_left_is_not_renewed() {
        let turns = Turns::new(1);
        let Poll::Ready(Some(held)) = step(pin!(turns.take("a"))) else {
            panic!("the only turn is free");
        };
        let mut older = pin!(turns.take("older"));
        {
            let mut gone = pin!(turns.take("gone"));
            assert!(step(gone.as_mut()).is_pending());
            assert!(step(older.as_mut()).is_pending());
        }

        turns.renew("gone");

        assert_eq!(waiting(&turns), ["older"]);
        drop(held);
        assert!(matches!(step(older.as_mut()), Poll::Ready(Some(_))));
    }
}
