use std::future::Future;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Wake, Waker};
use std::thread;

use leaky_bucket::RateLimiter;
use tokio::time::{self, Duration};

/// Sends a message the first time it is woken, and gives the receiver time to
/// block on the rate limiter which is doing the waking.
struct Trigger(Mutex<Option<mpsc::Sender<()>>>);

impl Wake for Trigger {
    fn wake(self: Arc<Self>) {
        if let Some(sender) = self.0.lock().unwrap().take() {
            sender.send(()).unwrap();
            thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// Waking many waiters temporarily gives up the lock. A core which is cancelled
/// at that point must hand back both its permits and its role.
async fn drop_core_while_draining(fair: bool, waiters: usize) {
    const REFILL: usize = 100;

    let interval = Duration::from_millis(50);

    let limiter = Arc::new(
        RateLimiter::builder()
            .initial(0)
            .refill(REFILL)
            .max(1000)
            .interval(interval)
            .fair(fair)
            .build(),
    );

    let mut noop = Context::from_waker(Waker::noop());

    let mut core = Box::pin(limiter.clone().acquire_owned(1));
    assert!(core.as_mut().poll(&mut noop).is_pending());
    assert!(core.is_core());

    let (sender, receiver) = mpsc::channel();
    let trigger = Waker::from(Arc::new(Trigger(Mutex::new(Some(sender)))));
    let mut cx = Context::from_waker(&trigger);

    let mut waiters = (0..waiters)
        .map(|_| Box::pin(limiter.acquire(1)))
        .collect::<Vec<_>>();

    for waiter in &mut waiters {
        assert!(waiter.as_mut().poll(&mut cx).is_pending());
    }

    let canceller = thread::spawn(move || {
        receiver.recv().unwrap();
        drop(core);
    });

    time::advance(interval).await;

    // Since the deadline has passed, this refills and wakes the waiters.
    let mut acquire = Box::pin(limiter.acquire(1));
    assert!(acquire.as_mut().poll(&mut noop).is_ready());

    canceller.join().unwrap();

    for waiter in &mut waiters {
        assert!(waiter.as_mut().poll(&mut noop).is_ready());
    }

    assert_eq!(limiter.balance(), REFILL - waiters.len() - 1);

    time::timeout(interval * 10, limiter.acquire(REFILL))
        .await
        .expect("another task should be able to take over as core");
}

#[tokio::test(start_paused = true)]
async fn test_drop_core_while_draining_fair() {
    drop_core_while_draining(true, 40).await;
}

#[tokio::test(start_paused = true)]
async fn test_drop_core_while_draining_unfair() {
    drop_core_while_draining(false, 40).await;
}

/// The lock is given up once the 16th task has been woken, which is the last one
/// here since the core is in the queue as well. There is nobody left to pick up
/// the permit that the core hands back, so it has to end up in the balance.
#[tokio::test(start_paused = true)]
async fn test_drop_core_after_draining() {
    drop_core_while_draining(true, 15).await;
}
