use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Wake, Waker};

use tokio::time::{self, Duration, Instant};

use leaky_bucket::RateLimiter;
use tokio::task::JoinSet;

#[tokio::test(start_paused = true)]
async fn test_drop() -> anyhow::Result<()> {
    let limiter = Arc::new(
        RateLimiter::builder()
            .initial(0)
            .refill(10)
            .interval(Duration::from_millis(50))
            .max(100)
            .build(),
    );

    let limiter = limiter.clone();

    let mut task = pin!(Some(limiter.acquire(10000)));

    let mut join_set = JoinSet::new();

    for _ in 0..10 {
        let limiter = limiter.clone();

        join_set.spawn(async move {
            limiter.acquire(10).await;
        });
    }

    tokio::select! {
        _ = time::sleep(Duration::from_millis(1000)) => {
            // Drop the task
            task.set(None);
        }
        _ = Option::as_pin_mut(task.as_mut()).unwrap() => {
        }
        // Should never complete, because we have a giant task waiting.
        _ = join_set.join_next() => {
        }
    }

    let mut released = 0;

    let start = Instant::now();

    while join_set.join_next().await.is_some() {
        released += 1;
    }

    assert!(Instant::now().duration_since(start).as_millis() <= 10);
    assert_eq!(released, 10);
    Ok(())
}

#[derive(Default)]
struct Flag(AtomicBool);

impl Flag {
    fn is_woken(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl Wake for Flag {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Release);
    }
}

/// The task which is woken to take over as core might be dropped before it gets
/// to run, in which case another one has to be woken.
#[tokio::test(start_paused = true)]
async fn test_drop_next_core() {
    let limiter = RateLimiter::builder()
        .initial(0)
        .refill(1)
        .interval(Duration::from_millis(50))
        .build();

    let a_flag = Arc::new(Flag::default());
    let a_waker = Waker::from(a_flag.clone());
    let b_flag = Arc::new(Flag::default());
    let b_waker = Waker::from(b_flag.clone());

    let mut core = Box::pin(limiter.acquire(1));
    let mut a = Box::pin(limiter.acquire(1));
    let mut b = Box::pin(limiter.acquire(1));

    let mut cx = Context::from_waker(Waker::noop());
    assert!(core.as_mut().poll(&mut cx).is_pending());
    let mut cx = Context::from_waker(&a_waker);
    assert!(a.as_mut().poll(&mut cx).is_pending());
    let mut cx = Context::from_waker(&b_waker);
    assert!(b.as_mut().poll(&mut cx).is_pending());

    core.await;
    assert!(b_flag.is_woken());
    assert!(!a_flag.is_woken());

    drop(b);
    assert!(a_flag.is_woken());
    a.await;
}
