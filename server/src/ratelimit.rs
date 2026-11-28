//! Token bucket per agent on commits (FR-S20, DESIGN.md §16.3, T4.3). Off unless both
//! `--rate-limit-rps` and `--rate-limit-burst` are given. The rule is the pure [`take`]; the shared
//! state is one packed `AtomicU64` per agent, updated with a compare-and-swap loop.

use dashmap::DashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// `burst × 1000` milli-tokens must fit in the 32 high bits of the state.
pub const MAX_BURST: u32 = 4_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    Limited { retry_after_ms: u64 },
}

/// A full bucket at `now_ms`: the state of an agent's first request.
pub fn full(now_ms: u32, burst: u32) -> u64 {
    (u64::from(burst) * 1000) << 32 | u64::from(now_ms)
}

/// One request at `now_ms` (ms since the limiter started, wrapping after ~49.7 days) against
/// `state = milli_tokens << 32 | last_ms`. R tokens/s = R milli-tokens/ms.
///
/// A reading *behind* `last_ms` (a wrapped difference over 2³¹ ms) counts as 0 ms elapsed and
/// keeps `last_ms`: another thread may have stored a slightly newer timestamp, and a plain
/// `wrapping_sub` would read that as ~49 days and refill the bucket.
pub fn take(state: u64, now_ms: u32, rps: u32, burst: u32) -> (u64, Decision) {
    let (milli, last) = (state >> 32, state as u32);
    let diff = now_ms.wrapping_sub(last);
    let (elapsed, stamp) = if diff > i32::MAX as u32 {
        (0, last)
    } else {
        (diff, now_ms)
    };
    let cap = u64::from(burst) * 1000;
    let tokens = cap.min(milli.saturating_add(u64::from(elapsed) * u64::from(rps)));
    if tokens >= 1000 {
        ((tokens - 1000) << 32 | u64::from(stamp), Decision::Allowed)
    } else {
        let retry_after_ms = (1000 - tokens).div_ceil(u64::from(rps));
        (
            tokens << 32 | u64::from(stamp),
            Decision::Limited { retry_after_ms },
        )
    }
}

pub struct RateLimiter {
    rps: u32,
    burst: u32,
    start: Instant,
    buckets: DashMap<Arc<str>, AtomicU64>,
    limited: AtomicU64,
}

impl RateLimiter {
    pub fn new(rps: u32, burst: u32) -> Result<Self, String> {
        if rps == 0 {
            return Err("--rate-limit-rps must be at least 1".into());
        }
        if burst == 0 || burst > MAX_BURST {
            return Err(format!(
                "--rate-limit-burst must be 1..={MAX_BURST}, got {burst}"
            ));
        }
        Ok(Self {
            rps,
            burst,
            start: Instant::now(),
            buckets: DashMap::new(),
            limited: AtomicU64::new(0),
        })
    }

    pub fn check(&self, agent_id: &str) -> Decision {
        // Truncation is the point: the timestamp wraps, and `take` handles the wrap.
        let now_ms = self.start.elapsed().as_millis() as u32;
        if !self.buckets.contains_key(agent_id) {
            self.buckets
                .entry(agent_id.into())
                .or_insert_with(|| AtomicU64::new(full(now_ms, self.burst)));
        }
        let Some(cell) = self.buckets.get(agent_id) else {
            return Decision::Allowed; // removed by a concurrent reset: a fresh bucket is full
        };
        // Relaxed is enough: the packed word is the only shared data, and nothing else is
        // published through it, so no other memory has to become visible with it.
        let mut current = cell.load(Ordering::Relaxed);
        loop {
            let (next, decision) = take(current, now_ms, self.rps, self.burst);
            match cell.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => {
                    if decision != Decision::Allowed {
                        self.limited.fetch_add(1, Ordering::Relaxed);
                    }
                    return decision;
                }
                Err(actual) => current = actual,
            }
        }
    }

    /// Requests refused so far (`/stats` `rate_limited_total`).
    pub fn limited_total(&self) -> u64 {
        self.limited.load(Ordering::Relaxed)
    }

    /// `POST /admin/reset`: every agent starts with a full bucket again.
    pub fn reset(&self) {
        self.buckets.clear();
        self.limited.store(0, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RPS: u32 = 10; // 1 token per 100 ms
    const BURST: u32 = 3;

    /// Runs `take` on a series of timestamps; returns the decisions.
    fn run(start: u32, times: &[u32]) -> Vec<Decision> {
        let mut state = full(start, BURST);
        times
            .iter()
            .map(|&t| {
                let (next, d) = take(state, t, RPS, BURST);
                state = next;
                d
            })
            .collect()
    }

    #[test]
    fn a_full_bucket_admits_the_burst_then_limits_with_the_time_to_one_token() {
        let d = run(0, &[0, 0, 0, 0]);
        assert_eq!(&d[..3], &[Decision::Allowed; 3]);
        assert_eq!(
            d[3],
            Decision::Limited {
                retry_after_ms: 100
            }
        );
    }

    #[test]
    fn after_one_over_rate_seconds_one_more_is_admitted() {
        let d = run(0, &[0, 0, 0, 40, 99, 100, 100]);
        assert_eq!(
            d[3],
            Decision::Limited { retry_after_ms: 60 },
            "400 of 1000 milli-tokens after 40 ms"
        );
        assert_eq!(
            d[4],
            Decision::Limited { retry_after_ms: 1 },
            "990 milli-tokens at 99 ms"
        );
        assert_eq!(d[5], Decision::Allowed, "one token at 100 ms");
        assert_eq!(
            d[6],
            Decision::Limited {
                retry_after_ms: 100
            }
        );
    }

    #[test]
    fn tokens_never_exceed_the_burst() {
        // A long idle refills to BURST, not more.
        let d = run(0, &[0, 0, 0, 1_000_000, 1_000_000, 1_000_000, 1_000_000]);
        assert_eq!(&d[3..6], &[Decision::Allowed; 3]);
        assert_eq!(
            d[6],
            Decision::Limited {
                retry_after_ms: 100
            }
        );
        let (state, _) = take(full(0, BURST), 4_000_000_000, RPS, BURST);
        assert!(state >> 32 <= u64::from(BURST) * 1000);
    }

    #[test]
    fn timestamps_wrapping_around_u32_max_still_refill() {
        let start = u32::MAX - 50;
        let d = run(start, &[start, start, start, start, 49]); // 100 ms later, across the wrap
        assert_eq!(
            d[3],
            Decision::Limited {
                retry_after_ms: 100
            }
        );
        assert_eq!(d[4], Decision::Allowed);
    }

    #[test]
    fn a_clock_reading_behind_the_stored_timestamp_does_not_refill() {
        // A thread whose clock reading is a little older than the timestamp another thread stored:
        // wrapping_sub would say ~49 days elapsed and refill the bucket. It must count as 0 ms.
        let d = run(1_000, &[1_000, 1_000, 1_000, 999, 998]);
        assert_eq!(
            d[3],
            Decision::Limited {
                retry_after_ms: 100
            }
        );
        assert_eq!(
            d[4],
            Decision::Limited {
                retry_after_ms: 100
            }
        );
    }

    #[test]
    fn retry_after_rounds_up_and_rates_are_validated() {
        let (_, d) = take(0, 0, 3, 1); // 0 tokens, 3 milli-tokens per ms: ceil(1000 / 3) = 334
        assert_eq!(
            d,
            Decision::Limited {
                retry_after_ms: 334
            }
        );
        assert!(RateLimiter::new(0, 1).is_err());
        assert!(RateLimiter::new(1, 0).is_err());
        assert!(RateLimiter::new(1, 4_000_001).is_err());
        assert!(RateLimiter::new(1, 4_000_000).is_ok());
    }
}
