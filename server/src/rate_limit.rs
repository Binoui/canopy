use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;

use crate::config::{RateLimitConfig, RateLimitRule};
use crate::error::ApiError;

const MAX_TRACKED_KEYS: usize = 65_536;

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

struct Inner {
    by_ip: HashMap<(LimitBucket, IpAddr), BucketState>,
    by_email: HashMap<(LimitBucket, String), BucketState>,
}

pub struct RateLimiter {
    config: RateLimitConfig,
    inner: Mutex<Inner>,
}

impl RateLimiter {
    pub fn new(config: RateLimitConfig) -> Self {
        Self {
            config,
            inner: Mutex::new(Inner {
                by_ip: HashMap::new(),
                by_email: HashMap::new(),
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
        let (ip_rule, email_rule) = self.rules(bucket);
        let now = Instant::now();
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if inner.by_ip.len() >= MAX_TRACKED_KEYS {
            inner
                .by_ip
                .retain(|(b, _), state| !state.is_full(self.rules(*b).0, now));
        }

        let ip_state = inner.by_ip.entry((bucket, ip)).or_insert(BucketState {
            tokens: f64::from(ip_rule.capacity),
            last_refill: now,
        });
        if let Err(retry_after) = ip_state.take(ip_rule, now) {
            return Err(ApiError::too_many_requests(retry_after));
        }

        if let Some(email) = normalized_email {
            if inner.by_email.len() >= MAX_TRACKED_KEYS {
                inner
                    .by_email
                    .retain(|(b, _), state| !state.is_full(self.rules(*b).1, now));
            }
            let email_state =
                inner
                    .by_email
                    .entry((bucket, email.to_owned()))
                    .or_insert(BucketState {
                        tokens: f64::from(email_rule.capacity),
                        last_refill: now,
                    });
            if let Err(retry_after) = email_state.take(email_rule, now) {
                return Err(ApiError::too_many_requests(retry_after));
            }
        }

        Ok(())
    }
}
