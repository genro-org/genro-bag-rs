//! Python-compatible retry presets. Sleeping is part of an explicit synchronous
//! resolver read; the policy never starts background work.
use super::{ResolverError, ResultValue};
use std::{collections::hash_map::RandomState, hash::BuildHasher, num::NonZeroU32, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryClass {
    Connection,
    Timeout,
    Io,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RetryPolicy {
    attempts: NonZeroU32,
    delay: Duration,
    backoff: f64,
    jitter: bool,
    classes: Vec<RetryClass>,
}

impl RetryPolicy {
    /// Empty classes means any loader error, matching Python's Exception.
    pub fn new(
        attempts: NonZeroU32,
        delay: Duration,
        backoff: f64,
        jitter: bool,
        classes: Vec<RetryClass>,
    ) -> Result<Self, ResolverError> {
        if !backoff.is_finite() || backoff < 0.0 {
            return Err(ResolverError::Load("invalid retry backoff".into()));
        }
        Ok(Self {
            attempts,
            delay,
            backoff,
            jitter,
            classes,
        })
    }
    pub fn network() -> Self {
        Self::new(
            3.try_into().unwrap(),
            Duration::from_secs(1),
            2.0,
            true,
            vec![RetryClass::Connection, RetryClass::Timeout, RetryClass::Io],
        )
        .unwrap()
    }
    pub fn aggressive() -> Self {
        Self::new(
            5.try_into().unwrap(),
            Duration::from_millis(500),
            2.0,
            true,
            vec![],
        )
        .unwrap()
    }
    pub fn gentle() -> Self {
        Self::new(
            2.try_into().unwrap(),
            Duration::from_secs(2),
            1.5,
            false,
            vec![RetryClass::Connection, RetryClass::Timeout],
        )
        .unwrap()
    }

    pub(super) fn run(&self, mut load: impl FnMut() -> ResultValue) -> ResultValue {
        let mut delay = self.delay.as_secs_f64();
        for attempt in 1..=self.attempts.get() {
            match load() {
                Err(error) => {
                    let class = match &error {
                        ResolverError::Classified { class, .. } => *class,
                        _ => RetryClass::Other,
                    };
                    if attempt == self.attempts.get()
                        || !(self.classes.is_empty() || self.classes.contains(&class))
                    {
                        return Err(error);
                    }
                    let factor = if self.jitter {
                        1.0 + 0.1 * (RandomState::new().hash_one(attempt) as f64 / u64::MAX as f64)
                    } else {
                        1.0
                    };
                    let pause = Duration::try_from_secs_f64(delay * factor).map_err(|_| {
                        ResolverError::Load("retry delay exceeds duration range".into())
                    })?;
                    std::thread::sleep(pause);
                    delay *= self.backoff;
                }
                ok => return ok,
            }
        }
        unreachable!("attempt count is nonzero")
    }
}
