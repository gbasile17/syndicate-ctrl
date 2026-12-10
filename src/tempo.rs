use crate::browser::relative_steps;
use rosc::{OscMessage, OscType};
use std::time::{Duration, Instant};

pub const MASTER_DIAL: u8 = 79;
const ACK_TIMEOUT: Duration = Duration::from_millis(500);

struct Pending {
    target: f32,
    sent: Instant,
}

pub struct MasterTempo {
    step: f32,
    queued: i32,
    pending: Option<Pending>,
}
impl Default for MasterTempo {
    fn default() -> Self {
        Self::new(0.1)
    }
}
impl MasterTempo {
    pub fn new(step: f32) -> Self {
        Self {
            step,
            queued: 0,
            pending: None,
        }
    }
    pub fn cancel(&mut self) {
        self.pending = None;
        self.queued = 0;
    }

    /// Only call for a changed authoritative BPM. Do not overwrite external changes.
    pub fn observe(&mut self, value: Option<f32>) {
        if let Some(pending) = &self.pending {
            if value.is_some_and(|bpm| (bpm - pending.target).abs() <= 0.001) {
                self.pending = None;
            } else {
                self.cancel();
            }
        }
    }

    pub fn turn(
        &mut self,
        value: u8,
        bpm: Option<f32>,
        now: Instant,
    ) -> Result<Vec<OscMessage>, &'static str> {
        let delta = relative_steps(value).ok_or("Invalid master encoder value")?;
        if delta == 0 {
            return Ok(vec![]);
        }
        if bpm.is_none() {
            return Err("Master BPM unknown; enable Header/BPM feedback");
        }
        self.queued = self.queued.saturating_add(i32::from(delta));
        self.poll(bpm, now)
    }

    pub fn poll(
        &mut self,
        bpm: Option<f32>,
        now: Instant,
    ) -> Result<Vec<OscMessage>, &'static str> {
        if let Some(pending) = &self.pending {
            if now.duration_since(pending.sent) >= ACK_TIMEOUT {
                self.cancel();
                return Err(
                    "Master BPM change was not confirmed; queued turns discarded. The header must own the clock.",
                );
            }
            return Ok(vec![]);
        }
        if self.queued == 0 {
            return Ok(vec![]);
        }
        let Some(bpm) = bpm.filter(|bpm| bpm.is_finite() && (20.0..=999.0).contains(bpm)) else {
            self.cancel();
            return Err("Master BPM feedback unavailable or invalid");
        };
        let target = (bpm + self.queued as f32 * self.step).clamp(20.0, 999.0);
        self.queued = 0;
        if (target - bpm).abs() < 0.0001 {
            return Ok(vec![]);
        }
        self.pending = Some(Pending { target, sent: now });
        Ok(vec![OscMessage {
            addr: "/AutoPilot/Header/BPM".into(),
            args: vec![OscType::Float(target)],
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn value(messages: Vec<OscMessage>) -> f32 {
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].addr, "/AutoPilot/Header/BPM");
        let OscType::Float(value) = messages[0].args[0] else {
            panic!()
        };
        value
    }
    #[test]
    fn turns_are_relative_to_feedback_with_no_speculative_bpm_updates() {
        let mut tempo = MasterTempo::default();
        let now = Instant::now();
        let first = value(tempo.turn(1, Some(120.0), now).unwrap());
        assert!((first - 120.1).abs() < 0.001);
        assert!(tempo.turn(3, Some(120.0), now).unwrap().is_empty());
        tempo.observe(Some(first));
        let second = value(tempo.poll(Some(first), now).unwrap());
        assert!((second - 120.4).abs() < 0.001);
        tempo.observe(Some(second));
        assert!((value(tempo.turn(127, Some(second), now).unwrap()) - 120.3).abs() < 0.001);
    }
    #[test]
    fn rejected_change_times_out_and_discards_queued_turns() {
        let mut tempo = MasterTempo::default();
        let now = Instant::now();
        tempo.turn(1, Some(120.0), now).unwrap();
        tempo.turn(20, Some(120.0), now).unwrap();
        assert!(tempo.poll(Some(120.0), now + ACK_TIMEOUT).is_err());
        assert!(
            tempo
                .poll(Some(120.0), now + ACK_TIMEOUT)
                .unwrap()
                .is_empty()
        );
        assert!(
            (value(tempo.turn(1, Some(120.0), now + ACK_TIMEOUT).unwrap()) - 120.1).abs() < 0.001
        );
    }
    #[test]
    fn external_change_cancels_pending_turns() {
        let mut tempo = MasterTempo::default();
        let now = Instant::now();
        tempo.turn(1, Some(120.0), now).unwrap();
        tempo.turn(10, Some(120.0), now).unwrap();
        tempo.observe(Some(128.0));
        assert!(tempo.poll(Some(128.0), now).unwrap().is_empty());
        assert!((value(tempo.turn(127, Some(128.0), now).unwrap()) - 127.9).abs() < 0.001);
    }
    #[test]
    fn unknown_feedback_and_limits_are_safe() {
        let mut tempo = MasterTempo::default();
        let now = Instant::now();
        assert!(tempo.turn(1, None, now).is_err());
        assert_eq!(value(tempo.turn(63, Some(998.9), now).unwrap()), 999.0);
        tempo.observe(Some(999.0));
        assert!(tempo.turn(1, Some(999.0), now).unwrap().is_empty());
        assert_eq!(value(tempo.turn(64, Some(20.1), now).unwrap()), 20.0);
    }
}
