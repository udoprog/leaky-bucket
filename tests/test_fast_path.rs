use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Barrier};
use std::task::{Context, Waker};
use std::thread;
use std::time::Duration;

use leaky_bucket::RateLimiter;

#[test]
fn test_fast_paths() {
    let limiter = Arc::new(
        RateLimiter::builder()
            .max(10000)
            .initial(10000)
            .fair(false)
            .build(),
    );

    let mut threads = Vec::new();

    for _ in 0..100 {
        let limiter = limiter.clone();

        threads.push(thread::spawn(move || {
            let waker = Waker::noop();
            let mut cx = Context::from_waker(waker);

            for _ in 0..100 {
                let acquire = pin!(limiter.acquire(1));
                assert!(acquire.poll(&mut cx).is_ready());
            }
        }));
    }

    for thread in threads {
        thread.join().unwrap();
    }
}

/// Threads which race for more permits than there are must be handed every
/// permit exactly once.
#[test]
fn test_fast_path_conserves_permits() {
    const THREADS: usize = if cfg!(miri) { 4 } else { 16 };
    const ATTEMPTS: usize = if cfg!(miri) { 50 } else { 2000 };
    const PERMITS: usize = THREADS * ATTEMPTS / 2;

    let limiter = Arc::new(
        RateLimiter::builder()
            .max(PERMITS)
            .initial(PERMITS)
            .interval(Duration::from_secs(3600))
            .fair(false)
            .build(),
    );

    let barrier = Arc::new(Barrier::new(THREADS));

    let threads = (0..THREADS)
        .map(|_| {
            let limiter = limiter.clone();
            let barrier = barrier.clone();

            thread::spawn(move || {
                barrier.wait();
                (0..ATTEMPTS).filter(|_| limiter.try_acquire(1)).count()
            })
        })
        .collect::<Vec<_>>();

    let acquired = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .sum::<usize>();

    assert_eq!(acquired, PERMITS);
    assert_eq!(limiter.balance(), 0);
}
