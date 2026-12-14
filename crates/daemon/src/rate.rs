//! Coarse rate limiting for the expensive RPC methods. Not a security boundary,
//! a way to stop a runaway client from spawning work in a loop.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct RateLimiter {
    windows: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns false when the key already used `max` calls inside `window`.
    pub fn check(&self, key: &str, max: usize, window: Duration) -> bool {
        self.check_at(key, max, window, Instant::now())
    }

    pub fn check_at(&self, key: &str, max: usize, window: Duration, now: Instant) -> bool {
        let Ok(mut windows) = self.windows.lock() else {
            return true;
        };
        let entries = windows.entry(key.to_string()).or_default();
        while entries
            .front()
            .is_some_and(|instant| now.duration_since(*instant) >= window)
        {
            entries.pop_front();
        }
        if entries.len() >= max {
            return false;
        }
        entries.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_up_to_the_limit_then_refuses_within_the_window() {
        let limiter = RateLimiter::new();
        let now = Instant::now();
        assert!(limiter.check_at("prompt", 2, Duration::from_secs(60), now));
        assert!(limiter.check_at("prompt", 2, Duration::from_secs(60), now));
        assert!(!limiter.check_at("prompt", 2, Duration::from_secs(60), now));
    }

    #[test]
    fn the_window_slides() {
        let limiter = RateLimiter::new();
        let start = Instant::now();
        assert!(limiter.check_at("prompt", 1, Duration::from_secs(10), start));
        assert!(!limiter.check_at("prompt", 1, Duration::from_secs(10), start));
        assert!(limiter.check_at(
            "prompt",
            1,
            Duration::from_secs(10),
            start + Duration::from_secs(11)
        ));
    }

    #[test]
    fn keys_are_independent() {
        let limiter = RateLimiter::new();
        let now = Instant::now();
        assert!(limiter.check_at("prompt", 1, Duration::from_secs(60), now));
        assert!(limiter.check_at("worktree", 1, Duration::from_secs(60), now));
    }
}
