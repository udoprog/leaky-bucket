use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Waker};
use std::thread;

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
