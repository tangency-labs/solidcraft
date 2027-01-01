//! Long searches in pieces. One is an `async fn` that awaits [`rest`] before each piece of its work:
//! [`now`] runs it to its end, and [`Steps`] a few pieces at a time, where there is no thread to
//! put it on and a window waits.

use std::future::{Future, poll_fn};
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};

/// A place to stop at and go on from.
pub async fn rest() {
    let mut rested = false;
    poll_fn(|_| {
        if std::mem::replace(&mut rested, true) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

/// What `work` comes to, without a stop. It may wait for nothing but [`rest`].
pub fn now<F: Future>(work: F) -> F::Output {
    let mut work = pin!(work);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(out) = work.as_mut().poll(&mut cx) {
            return out;
        }
    }
}

/// Work under way. Dropped, it is given up.
pub struct Steps<T>(Pin<Box<dyn Future<Output = T>>>);

impl<T> Steps<T> {
    /// `work`, not begun.
    pub fn new(work: impl Future<Output = T> + 'static) -> Steps<T> {
        Steps(Box::pin(work))
    }

    /// One piece, and more while `more` says so; what it came to at its end. Not to be called
    /// again after that.
    pub fn go_on(&mut self, more: &dyn Fn() -> bool) -> Option<T> {
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(out) = self.0.as_mut().poll(&mut cx) {
                return Some(out);
            }
            if !more() {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn count(to: u32) -> u32 {
        for _ in 0..to {
            rest().await;
        }
        to
    }

    #[test]
    fn work_stops_at_each_rest_and_ends_the_same() {
        assert_eq!(now(count(7)), 7);
        let mut work = Steps::new(count(7));
        for _ in 0..7 {
            assert_eq!(work.go_on(&|| false), None);
        }
        assert_eq!(work.go_on(&|| false), Some(7));
        assert_eq!(Steps::new(count(7)).go_on(&|| true), Some(7));
    }
}
