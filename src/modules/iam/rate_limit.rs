//! In-process sliding-window limiter for authentication endpoints.
//!
//! Application-level brute-force protection before password/MFA verification
//! (PLAN Section 10). Keys are usernames or hashed tokens, never raw secrets.
//! It is intentionally single-process; a horizontally scaled deployment must
//! replace it with a shared Redis-backed counter and enforce account + client
//! IP limits at the trusted reverse proxy.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_TRACKED_KEYS: usize = 10_000;

/// Sliding-window attempt counter keyed by an opaque identifier.
#[derive(Debug)]
pub struct AuthRateLimiter {
    max_attempts: usize,
    window: Duration,
    entries: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl AuthRateLimiter {
    pub fn new(max_attempts: usize, window: Duration) -> Self {
        Self {
            max_attempts: max_attempts.max(1),
            window,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Records an attempt. Returns `Err(retry_after_seconds)` when the key is
    /// over the limit for the current window.
    pub fn check_and_record(&self, key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut entries = match self.entries.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if entries.len() >= MAX_TRACKED_KEYS {
            entries.retain(|_, queue| {
                queue
                    .back()
                    .is_some_and(|last| now.duration_since(*last) < self.window)
            });
        }
        let queue = entries.entry(key.to_string()).or_default();
        while queue
            .front()
            .is_some_and(|timestamp| now.duration_since(*timestamp) >= self.window)
        {
            queue.pop_front();
        }
        if queue.len() >= self.max_attempts {
            let waited = queue
                .front()
                .map(|timestamp| now.duration_since(*timestamp))
                .unwrap_or_default();
            let retry_after = self.window.saturating_sub(waited).as_secs().max(1);
            return Err(retry_after);
        }
        queue.push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_limiter_blocks_after_max_attempts() {
        let limiter = AuthRateLimiter::new(2, Duration::from_secs(60));
        assert!(limiter.check_and_record("login:alice").is_ok());
        assert!(limiter.check_and_record("login:alice").is_ok());
        let retry_after = limiter
            .check_and_record("login:alice")
            .expect_err("third attempt is limited");
        assert!((1..=60).contains(&retry_after));
        assert!(
            limiter.check_and_record("login:bob").is_ok(),
            "keys are independent"
        );
    }

    #[test]
    fn test_limiter_window_expires() {
        let limiter = AuthRateLimiter::new(1, Duration::from_millis(10));
        assert!(limiter.check_and_record("login:alice").is_ok());
        assert!(limiter.check_and_record("login:alice").is_err());
        std::thread::sleep(Duration::from_millis(15));
        assert!(limiter.check_and_record("login:alice").is_ok());
    }
}
