use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;

use crate::config::{RateLimitConfig, RateLimitRule};
use crate::error::ApiError;

const MAX_TRACKED_KEYS: usize = 65_536;
const AMORTIZED_SWEEP_STEPS: usize = 4;
const ADMISSION_SWEEP_STEPS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LimitBucket {
    Prelogin,
    SignUp,
    SignIn,
    Reset,
}

#[derive(Clone, Copy, Debug)]
struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

impl BucketState {
    fn take(&mut self, rule: RateLimitRule, now: Instant) -> Result<(), u64> {
        let cap = f64::from(rule.capacity);
        let rate = cap / rule.window_secs as f64;
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        self.tokens = (self.tokens + elapsed * rate).min(cap);
        self.last_refill = now;

        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            Ok(())
        } else {
            let needed = 1.0 - self.tokens;
            let wait_secs = (needed / rate).ceil().max(1.0) as u64;
            Err(wait_secs)
        }
    }

    fn is_full(&self, rule: RateLimitRule, now: Instant) -> bool {
        let cap = f64::from(rule.capacity);
        let rate = cap / rule.window_secs as f64;
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        self.tokens + elapsed * rate >= cap
    }
}

struct BoundedBuckets<K> {
    max_keys: usize,
    next_gen: u64,
    entries: HashMap<K, (BucketState, u64)>,
    queue: VecDeque<(K, u64)>,
}

impl<K: Clone + Eq + Hash> BoundedBuckets<K> {
    fn new(max_keys: usize) -> Self {
        Self {
            max_keys: max_keys.max(1),
            next_gen: 0,
            entries: HashMap::new(),
            queue: VecDeque::new(),
        }
    }

    fn sweep_steps(&mut self, steps: usize, now: Instant, rule_for: impl Fn(&K) -> RateLimitRule) {
        for _ in 0..steps {
            let Some((key, queued_gen)) = self.queue.pop_front() else {
                break;
            };
            let should_remove = match self.entries.get(&key) {
                Some((state, current_gen)) if *current_gen == queued_gen => {
                    if state.is_full(rule_for(&key), now) {
                        true
                    } else {
                        self.queue.push_back((key.clone(), queued_gen));
                        false
                    }
                }
                _ => false,
            };
            if should_remove {
                self.entries.remove(&key);
            }
        }
    }

    fn check_and_take(
        &mut self,
        key: K,
        rule: RateLimitRule,
        now: Instant,
        rule_for: impl Fn(&K) -> RateLimitRule,
    ) -> Result<(), ApiError> {
        self.sweep_steps(AMORTIZED_SWEEP_STEPS, now, &rule_for);

        if let Some((state, gen)) = self.entries.get_mut(&key) {
            let res = state.take(rule, now);
            self.next_gen = self.next_gen.wrapping_add(1);
            *gen = self.next_gen;
            self.queue.push_back((key, self.next_gen));
            return res.map_err(ApiError::too_many_requests);
        }

        if self.entries.len() >= self.max_keys {
            self.sweep_steps(ADMISSION_SWEEP_STEPS, now, &rule_for);
            if self.entries.len() >= self.max_keys {
                return Err(ApiError::service_unavailable(1));
            }
        }

        let mut state = BucketState {
            tokens: f64::from(rule.capacity),
            last_refill: now,
        };
        let res = state.take(rule, now);
        self.next_gen = self.next_gen.wrapping_add(1);
        let gen = self.next_gen;
        self.entries.insert(key.clone(), (state, gen));
        self.queue.push_back((key, gen));
        res.map_err(ApiError::too_many_requests)
    }
}

struct Inner {
    by_ip: BoundedBuckets<(LimitBucket, IpAddr)>,
    by_email: BoundedBuckets<(LimitBucket, String)>,
}

pub struct RateLimiter {
    config: RateLimitConfig,
    inner: Mutex<Inner>,
}

impl RateLimiter {
    pub fn new(config: RateLimitConfig) -> Self {
        Self::with_max_keys(config, MAX_TRACKED_KEYS)
    }

    pub fn with_max_keys(config: RateLimitConfig, max_keys: usize) -> Self {
        Self {
            config,
            inner: Mutex::new(Inner {
                by_ip: BoundedBuckets::new(max_keys),
                by_email: BoundedBuckets::new(max_keys),
            }),
        }
    }

    fn rules(&self, bucket: LimitBucket) -> (RateLimitRule, RateLimitRule) {
        match bucket {
            LimitBucket::Prelogin => (self.config.prelogin_per_ip, self.config.prelogin_per_email),
            LimitBucket::SignUp => (self.config.signup_per_ip, self.config.signup_per_email),
            LimitBucket::SignIn => (self.config.signin_per_ip, self.config.signin_per_email),
            LimitBucket::Reset => (self.config.reset_per_ip, self.config.reset_per_email),
        }
    }

    pub fn check(
        &self,
        bucket: LimitBucket,
        ip: IpAddr,
        normalized_email: Option<&str>,
    ) -> Result<(), ApiError> {
        self.check_at(bucket, ip, normalized_email, Instant::now())
    }

    fn check_at(
        &self,
        bucket: LimitBucket,
        ip: IpAddr,
        normalized_email: Option<&str>,
        now: Instant,
    ) -> Result<(), ApiError> {
        let (ip_rule, email_rule) = self.rules(bucket);
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        inner
            .by_ip
            .check_and_take((bucket, ip), ip_rule, now, |(b, _)| self.rules(*b).0)?;

        if let Some(email) = normalized_email {
            inner.by_email.check_and_take(
                (bucket, email.to_owned()),
                email_rule,
                now,
                |(b, _)| self.rules(*b).1,
            )?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::time::Duration;

    use super::*;

    #[test]
    fn hard_cap_enforced_and_amortized_expiry_reclaims_refilled_keys() {
        let cfg = RateLimitConfig {
            prelogin_per_ip: RateLimitRule {
                capacity: 2,
                window_secs: 10,
            },
            ..RateLimitConfig::default()
        };
        let limiter = RateLimiter::with_max_keys(cfg, 2);
        let t0 = Instant::now();
        let ip1 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
        let ip2 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));
        let ip3 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 3));

        assert!(limiter
            .check_at(LimitBucket::Prelogin, ip1, None, t0)
            .is_ok());
        assert!(limiter
            .check_at(LimitBucket::Prelogin, ip2, None, t0)
            .is_ok());

        let err = limiter
            .check_at(LimitBucket::Prelogin, ip3, None, t0)
            .unwrap_err();
        assert_eq!(err.status.as_u16(), 503);
        assert!(err.retry_after.is_some());

        let later = t0 + Duration::from_secs(11);
        assert!(
            limiter
                .check_at(LimitBucket::Prelogin, ip3, None, later)
                .is_ok(),
            "amortized expiry must reclaim refilled entries"
        );
    }
}
