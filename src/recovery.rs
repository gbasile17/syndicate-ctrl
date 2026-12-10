use std::time::{Duration, Instant};

/// Bounded backoff, polled by an owner; never sleeps in the control path.
pub struct Retry {
    next: Instant,
    delay: Duration,
}
impl Retry {
    pub fn new(now: Instant) -> Self {
        Self {
            next: now,
            delay: Duration::from_secs(1),
        }
    }
    pub fn due(&self, now: Instant) -> bool {
        now >= self.next
    }
    pub fn failed(&mut self, now: Instant) {
        self.next = now + self.delay;
        self.delay = (self.delay * 2).min(Duration::from_secs(5));
    }
    pub fn reset(&mut self, now: Instant) {
        *self = Self::new(now);
    }
}

/// Independently reconnect an output without stopping another output or the input owner.
pub struct Output<T> {
    value: Option<T>,
    retry: Retry,
    name: &'static str,
    last_error: Option<String>,
}
impl<T> Output<T> {
    pub fn new(name: &'static str, now: Instant) -> Self {
        Self {
            value: None,
            retry: Retry::new(now),
            name,
            last_error: None,
        }
    }
    pub fn reset(&mut self, now: Instant) {
        self.value = None;
        self.last_error = None;
        self.retry.reset(now);
    }
    pub fn tick(
        &mut self,
        now: Instant,
        open: impl FnOnce() -> anyhow::Result<T>,
        update: impl FnOnce(&mut T, bool) -> anyhow::Result<()>,
    ) {
        let mut opened = false;
        if self.value.is_none() {
            if !self.retry.due(now) {
                return;
            }
            match open() {
                Ok(value) => {
                    self.value = Some(value);
                    opened = true;
                }
                Err(error) => {
                    self.last_error = Some(format!("{error:#}"));
                    eprintln!("{} unavailable: {error:#}; retrying.", self.name);
                    self.retry.failed(now);
                    return;
                }
            }
        }
        match update(self.value.as_mut().unwrap(), opened) {
            Ok(()) => {
                self.last_error = None;
                if opened {
                    println!("{} connected.", self.name);
                }
                self.retry.reset(now);
            }
            Err(error) => {
                self.last_error = Some(format!("{error:#}"));
                eprintln!("{} failed: {error:#}; retrying independently.", self.name);
                self.value = None;
                self.retry.failed(now);
            }
        }
    }
    pub fn problem(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
    pub fn get(&self) -> Option<&T> {
        self.value.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_failure_drops_handle_and_reconnects_with_latest_state() {
        let now = Instant::now();
        let mut output = Output::new("test", now);
        output.tick(
            now,
            || Ok(1),
            |_, opened| {
                assert!(opened);
                anyhow::bail!("disconnected")
            },
        );
        assert!(output.get().is_none());
        output.tick(now, || panic!("must back off"), |_, _| Ok(()));
        output.tick(
            now + Duration::from_secs(1),
            || Ok(2),
            |value, opened| {
                assert!(opened);
                *value = 99;
                Ok(())
            },
        );
        assert_eq!(output.get(), Some(&99));
        output.reset(now);
        assert!(output.get().is_none());
    }
    #[test]
    fn retries_are_delayed_bounded_and_resettable() {
        let mut now = Instant::now();
        let mut retry = Retry::new(now);
        for seconds in [1, 2, 4, 5, 5] {
            assert!(retry.due(now));
            retry.failed(now);
            assert!(!retry.due(now + Duration::from_millis(seconds * 1000 - 1)));
            now += Duration::from_secs(seconds);
        }
        retry.reset(now);
        retry.failed(now);
        assert!(retry.due(now + Duration::from_secs(1)));
    }
}
