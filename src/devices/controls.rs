//! Reusable controls independent of MIDI encoding and OSC addresses.
use std::time::{Duration, Instant};

/// Absolute-control pickup for faders/knobs. Module API (see docs/adding-a-controller.md);
/// no built-in module currently uses it, but its behavior is covered by tests below.
#[allow(dead_code)]
pub struct Pickup {
    min: f32,
    max: f32,
    tolerance: f32,
    ack_tolerance: f32,
    physical: Option<f32>,
    observed: Option<f32>,
    acquired: bool,
    pending: Option<(f32, Instant)>,
    queued: Option<f32>,
}
#[allow(dead_code)]
impl Pickup {
    pub fn new(min: f32, max: f32, tolerance: f32, ack_tolerance: f32) -> Self {
        assert!(min.is_finite() && max.is_finite() && min < max);
        assert!(
            tolerance.is_finite()
                && tolerance >= 0.0
                && ack_tolerance.is_finite()
                && ack_tolerance >= 0.0
        );
        Self {
            min,
            max,
            tolerance,
            ack_tolerance,
            physical: None,
            observed: None,
            acquired: false,
            pending: None,
            queued: None,
        }
    }
    pub fn observe(&mut self, value: Option<f32>) {
        let value = value.filter(|v| v.is_finite() && (self.min..=self.max).contains(v));
        if value != self.observed {
            if self.pending.is_some_and(|(target, _)| {
                value.is_some_and(|v| (v - target).abs() < self.ack_tolerance)
            }) {
                self.pending = None;
            } else {
                self.acquired = false;
                self.pending = None;
                self.queued = None;
            }
        }
        self.observed = value;
    }
    pub fn turn(&mut self, value: f32) {
        if !value.is_finite() || !(self.min..=self.max).contains(&value) {
            return;
        }
        let Some(target) = self.observed else {
            return;
        };
        let previous = self.physical.replace(value);
        if !self.acquired {
            self.acquired = (value - target).abs() <= self.tolerance
                || previous.is_some_and(|p| (p - target) * (value - target) <= 0.0);
        }
        if self.acquired {
            self.queued = Some(value);
        }
    }
    pub fn poll(&mut self, now: Instant) -> Option<f32> {
        if let Some((_, sent)) = self.pending {
            if now.duration_since(sent) >= Duration::from_millis(500) {
                self.pending = None;
                self.queued = None;
                self.acquired = false;
            }
            return None;
        }
        let target = self.queued.take()?;
        if self.observed.is_some_and(|v| (v - target).abs() < 0.0001) {
            return None;
        }
        self.pending = Some((target, now));
        Some(target)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crossing_acknowledgement_and_latest_value_queue() {
        let now = Instant::now();
        let mut p = Pickup::new(0., 1., 0.01, 0.0003);
        p.turn(0.1);
        assert_eq!(p.poll(now), None);
        p.observe(Some(0.5));
        p.turn(0.2);
        assert_eq!(p.poll(now), None);
        p.turn(0.6);
        assert_eq!(p.poll(now), Some(0.6));
        p.turn(0.7);
        p.turn(0.8);
        assert_eq!(p.poll(now), None);
        p.observe(Some(0.6));
        assert_eq!(p.poll(now), Some(0.8));
    }
    #[test]
    fn external_changes_invalid_values_and_timeout_do_not_jump() {
        let now = Instant::now();
        let mut p = Pickup::new(-1., 1., 0.01, 0.0003);
        p.observe(Some(0.));
        p.turn(0.);
        p.turn(0.1);
        assert_eq!(p.poll(now), Some(0.1));
        p.turn(0.9);
        assert_eq!(p.poll(now + Duration::from_secs(1)), None);
        assert_eq!(p.poll(now + Duration::from_secs(2)), None);
        p.observe(Some(-0.5));
        p.turn(0.8);
        assert_eq!(p.poll(now), None);
        p.turn(f32::NAN);
        p.turn(5.);
        assert_eq!(p.poll(now), None);
        p.observe(None);
        p.turn(-0.5);
        assert_eq!(p.poll(now), None);
    }
}
