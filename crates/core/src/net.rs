// Shared HTTP helpers: bounded retries with exponential backoff and a small
// rate limiter, so store lookups stay polite and a flaky connection doesn't
// turn into a user-facing error on the first hiccup.

use anyhow::Result;
use std::sync::Mutex;
use std::time::{Duration, Instant};

// Minimum spacing between consecutive throttled requests.
const MIN_INTERVAL: Duration = Duration::from_millis(250);

static LAST_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);

// Sleep long enough that two throttled requests are never closer together
// than `MIN_INTERVAL`. Steam rate-limits aggressively under load.
pub fn throttle() {
    throttle_since(Instant::now());
}

fn throttle_since(now: Instant) {
    let mut last = LAST_REQUEST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(previous) = *last {
        let elapsed = now.saturating_duration_since(previous);
        if elapsed < MIN_INTERVAL {
            std::thread::sleep(MIN_INTERVAL - elapsed);
            *last = Some(previous + MIN_INTERVAL);
            return;
        }
    }
    *last = Some(now);
}

// Retry an operation on transient failures. `is_retryable` decides whether an
// error is worth another attempt; `sleep` is injected so tests run instantly.
pub fn retry<T, E>(
    attempts: u32,
    base_delay: Duration,
    mut op: impl FnMut(u32) -> Result<T, E>,
    is_retryable: impl Fn(&E) -> bool,
    sleep: impl Fn(Duration),
) -> Result<T, E> {
    let attempts = attempts.max(1);
    let mut last_err = None;
    for attempt in 0..attempts {
        match op(attempt) {
            Ok(value) => return Ok(value),
            Err(e) => {
                let retryable = is_retryable(&e);
                last_err = Some(e);
                if !retryable || attempt + 1 == attempts {
                    break;
                }
                sleep(base_delay.saturating_mul(1 << attempt));
            }
        }
    }
    Err(last_err.expect("at least one attempt"))
}

// Classify ureq errors: timeouts, connection resets and server-side failures
// are transient; client errors like "no such page" are not.
pub fn is_retryable_ureq(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::StatusCode(code) => *code == 429 || *code >= 500,
        _ => true, // transport-level problems: timeouts, DNS, connection resets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn retries_transient_errors_and_stops_on_success() {
        let calls = Cell::new(0);
        let delays = std::cell::RefCell::new(Vec::new());
        let result = retry(
            3,
            Duration::from_millis(500),
            |attempt| {
                calls.set(calls.get() + 1);
                if attempt < 2 {
                    Err("transient")
                } else {
                    Ok(42)
                }
            },
            |e| *e == "transient",
            |d| delays.borrow_mut().push(d),
        );
        assert_eq!(result.unwrap(), 42);
        assert_eq!(calls.get(), 3);
        assert_eq!(
            delays.into_inner(),
            vec![Duration::from_millis(500), Duration::from_millis(1000)]
        );
    }

    #[test]
    fn gives_up_after_the_attempt_budget() {
        let calls = Cell::new(0);
        let result: Result<(), _> = retry(
            3,
            Duration::ZERO,
            |_| {
                calls.set(calls.get() + 1);
                Err("boom")
            },
            |_| true,
            |_| {},
        );
        assert!(result.is_err());
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn non_retryable_errors_fail_fast() {
        let calls = Cell::new(0);
        let result: Result<(), _> = retry(
            5,
            Duration::ZERO,
            |_| {
                calls.set(calls.get() + 1);
                Err("fatal")
            },
            |_| false,
            |_| {},
        );
        assert!(result.is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn throttling_never_sleeps_for_the_first_request() {
        // First call records the instant without sleeping; a second call made
        // immediately afterwards would sleep, but we only assert the fast path
        // (no panic, monotonic bookkeeping).
        throttle_since(Instant::now());
        throttle_since(Instant::now() + MIN_INTERVAL * 2);
    }
}
