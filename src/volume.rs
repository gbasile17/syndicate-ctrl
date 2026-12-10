use crate::browser::relative_steps;
use rosc::{OscMessage, OscType};
use std::time::{Duration, Instant};

/// Right encoder of each physical deck pair: encoders 2, 4, 6 and 8.
pub fn deck_for_cc(cc: u8) -> Option<usize> {
    match cc {
        72 => Some(0),
        74 => Some(1),
        76 => Some(2),
        78 => Some(3),
        _ => None,
    }
}
const ACK_TIMEOUT: Duration = Duration::from_millis(500);

struct Pending {
    target: f32,
    sent: Instant,
}
#[derive(Default)]
struct Channel {
    queued: i32,
    pending: Option<Pending>,
}
impl Channel {
    fn cancel(&mut self) {
        self.queued = 0;
        self.pending = None;
    }
    fn observe(&mut self, value: Option<f32>) {
        if let Some(pending) = &self.pending {
            if value.is_some_and(|value| (value - pending.target).abs() <= 0.0002) {
                self.pending = None;
            } else {
                self.cancel();
            }
        }
    }
    fn poll(
        &mut self,
        value: Option<f32>,
        step: f32,
        now: Instant,
    ) -> Result<Option<f32>, &'static str> {
        if let Some(pending) = &self.pending {
            if now.duration_since(pending.sent) >= ACK_TIMEOUT {
                self.cancel();
                return Err(
                    "Volume change not confirmed; queued turns discarded. Check feedback and the app's fader lock.",
                );
            }
            return Ok(None);
        }
        if self.queued == 0 {
            return Ok(None);
        }
        let Some(value) = value.filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
        else {
            self.cancel();
            return Err("Volume unknown; enable Mixer/CH1–4/Volume feedback");
        };
        let target = (value + self.queued as f32 * step).clamp(0.0, 1.0);
        self.queued = 0;
        if (target - value).abs() < 0.00001 {
            return Ok(None);
        }
        self.pending = Some(Pending { target, sent: now });
        Ok(Some(target))
    }
}

pub struct Volumes {
    channels: [Channel; 4],
    step: f32,
}
impl Default for Volumes {
    fn default() -> Self {
        Self::new(0.005)
    }
}
fn command(deck: usize, value: f32) -> OscMessage {
    OscMessage {
        addr: format!("/AutoPilot/Mixer/CH{}/Volume", deck + 1),
        args: vec![OscType::Float(value)],
    }
}
impl Volumes {
    pub fn new(step: f32) -> Self {
        Self {
            channels: Default::default(),
            step,
        }
    }
    pub fn cancel(&mut self) {
        for channel in &mut self.channels {
            channel.cancel();
        }
    }
    pub fn observe(&mut self, deck: usize, value: Option<f32>) {
        self.channels[deck].observe(value);
    }
    pub fn turn(
        &mut self,
        deck: usize,
        value: u8,
        confirmed: Option<f32>,
        now: Instant,
    ) -> Result<Vec<OscMessage>, &'static str> {
        let steps = relative_steps(value).ok_or("Invalid volume encoder value")?;
        if steps == 0 {
            return Ok(vec![]);
        }
        if confirmed.is_none() {
            return Err("Volume unknown; enable Mixer/CH1–4/Volume feedback");
        }
        let channel = &mut self.channels[deck];
        channel.queued = channel.queued.saturating_add(i32::from(steps));
        Ok(channel
            .poll(confirmed, self.step, now)?
            .map(|value| vec![command(deck, value)])
            .unwrap_or_default())
    }
    /// Keep channels independent: one timeout must not discard another channel's command.
    pub fn poll(
        &mut self,
        confirmed: &[Option<f32>; 4],
        now: Instant,
    ) -> (Vec<OscMessage>, Vec<(usize, &'static str)>) {
        let mut commands = vec![];
        let mut errors = vec![];
        for (deck, channel) in self.channels.iter_mut().enumerate() {
            match channel.poll(confirmed[deck], self.step, now) {
                Ok(Some(value)) => commands.push(command(deck, value)),
                Ok(None) => (),
                Err(reason) => errors.push((deck, reason)),
            }
        }
        (commands, errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn value(messages: &[OscMessage]) -> f32 {
        assert_eq!(messages.len(), 1);
        let OscType::Float(value) = messages[0].args[0] else {
            panic!()
        };
        value
    }
    #[test]
    fn physical_pair_mapping_preserves_other_encoders() {
        for cc in 0..=127 {
            assert_eq!(
                deck_for_cc(cc),
                match cc {
                    72 | 74 | 76 | 78 => Some((cc as usize - 72) / 2),
                    _ => None,
                }
            );
        }
    }
    #[test]
    fn all_channels_send_relative_volume_not_deck_tempo() {
        let mut volumes = Volumes::default();
        let now = Instant::now();
        for deck in 0..4 {
            let commands = volumes.turn(deck, 1, Some(0.5), now).unwrap();
            assert_eq!(
                commands[0].addr,
                format!("/AutoPilot/Mixer/CH{}/Volume", deck + 1)
            );
            assert!((value(&commands) - 0.505).abs() < 0.0001);
            volumes.observe(deck, Some(0.505));
            assert!(
                (value(&volumes.turn(deck, 126, Some(0.505), now).unwrap()) - 0.495).abs() < 0.0001
            );
        }
    }
    #[test]
    fn queued_turns_wait_for_feedback_and_external_changes_cancel_them() {
        let mut volumes = Volumes::default();
        let now = Instant::now();
        volumes.turn(0, 1, Some(0.5), now).unwrap();
        assert!(volumes.turn(0, 4, Some(0.5), now).unwrap().is_empty());
        volumes.observe(0, Some(0.505));
        let (commands, errors) = volumes.poll(&[Some(0.505); 4], now);
        assert!(errors.is_empty());
        assert!((value(&commands) - 0.525).abs() < 0.0001);
        volumes.turn(0, 4, Some(0.505), now).unwrap();
        volumes.observe(0, Some(0.2));
        assert!(volumes.poll(&[Some(0.2); 4], now).0.is_empty());
        assert!((value(&volumes.turn(0, 1, Some(0.2), now).unwrap()) - 0.205).abs() < 0.0001);
    }
    #[test]
    fn timeout_isolated_from_other_channels_and_limits_are_clamped() {
        let mut volumes = Volumes::default();
        let now = Instant::now();
        volumes.turn(0, 1, Some(0.5), now).unwrap();
        volumes.turn(1, 1, Some(0.5), now).unwrap();
        volumes.turn(1, 2, Some(0.5), now).unwrap();
        volumes.observe(1, Some(0.505));
        let (commands, errors) =
            volumes.poll(&[Some(0.5), Some(0.505), None, None], now + ACK_TIMEOUT);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, 0);
        assert_eq!(commands[0].addr, "/AutoPilot/Mixer/CH2/Volume");
        assert!(volumes.turn(2, 1, None, now).is_err());
        assert_eq!(value(&volumes.turn(2, 63, Some(0.99), now).unwrap()), 1.0);
        assert_eq!(value(&volumes.turn(3, 64, Some(0.01), now).unwrap()), 0.0);
        volumes.observe(2, Some(1.0));
        assert!(volumes.turn(2, 1, Some(1.0), now).unwrap().is_empty());
    }
}
