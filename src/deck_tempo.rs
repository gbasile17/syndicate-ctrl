use crate::{browser::relative_steps, feedback::Deck};
use rosc::{OscMessage, OscType};
use std::time::{Duration, Instant};

pub fn deck_for_cc(cc: u8) -> Option<usize> {
    match cc {
        71 => Some(0),
        73 => Some(1),
        75 => Some(2),
        77 => Some(3),
        _ => None,
    }
}
#[derive(Default)]
struct Channel {
    queued: i32,
    pending: Option<(f32, Instant)>,
}
#[derive(Default)]
pub struct DeckTempos {
    channels: [Channel; 4],
}
const STEP: f32 = 0.005;
const TIMEOUT: Duration = Duration::from_millis(500);
fn available(deck: &Deck) -> bool {
    deck.loaded == Some(true)
        && deck.tempo_slider_enabled == Some(true)
        && deck
            .tempo_slider
            .is_some_and(|v| v.is_finite() && (-1.0..=1.0).contains(&v))
}
impl DeckTempos {
    pub fn cancel(&mut self) {
        self.channels = Default::default();
    }
    pub fn observe(&mut self, old: &[Deck; 4], new: &[Deck; 4]) {
        for (i, channel) in self.channels.iter_mut().enumerate() {
            if !available(&new[i])
                || old[i].loaded != new[i].loaded
                || old[i].title != new[i].title
                || old[i].artist != new[i].artist
            {
                *channel = Channel::default();
            } else if old[i].tempo_slider != new[i].tempo_slider
                && let Some((target, _)) = channel.pending
            {
                if new[i]
                    .tempo_slider
                    .is_some_and(|value| (target - value).abs() <= 0.0002)
                {
                    channel.pending = None;
                } else {
                    *channel = Channel::default();
                }
            }
        }
    }
    pub fn turn(
        &mut self,
        index: usize,
        value: u8,
        deck: &Deck,
        now: Instant,
    ) -> Result<Vec<OscMessage>, &'static str> {
        let delta = relative_steps(value).ok_or("Invalid tempo encoder value")?;
        if delta == 0 {
            return Ok(vec![]);
        }
        if !available(deck) {
            self.channels[index] = Channel::default();
            return Err(
                "Deck tempo unavailable: enable TempoSlider and TempoSliderEnabled feedback; synced followers are locked",
            );
        }
        self.channels[index].queued = self.channels[index].queued.saturating_add(i32::from(delta));
        Ok(self.poll_one(index, deck, now)?.into_iter().collect())
    }
    fn poll_one(
        &mut self,
        index: usize,
        deck: &Deck,
        now: Instant,
    ) -> Result<Option<OscMessage>, &'static str> {
        let channel = &mut self.channels[index];
        if !available(deck) {
            *channel = Channel::default();
            return Ok(None);
        }
        if let Some((_, sent)) = channel.pending {
            if now.duration_since(sent) >= TIMEOUT {
                *channel = Channel::default();
                return Err("Deck tempo change not confirmed; queued turns discarded");
            }
            return Ok(None);
        }
        if channel.queued == 0 {
            return Ok(None);
        }
        let value = deck.tempo_slider.unwrap();
        let target = (value + channel.queued as f32 * STEP).clamp(-1.0, 1.0);
        channel.queued = 0;
        if (target - value).abs() < 0.00001 {
            return Ok(None);
        }
        channel.pending = Some((target, now));
        Ok(Some(OscMessage {
            addr: format!("/AutoPilot/Deck/{}/TempoSlider", index + 1),
            args: vec![OscType::Float(target)],
        }))
    }
    pub fn poll(&mut self, decks: &[Deck; 4], now: Instant) -> Vec<OscMessage> {
        let mut messages = vec![];
        for (index, deck) in decks.iter().enumerate() {
            match self.poll_one(index, deck, now) {
                Ok(Some(message)) => messages.push(message),
                Ok(None) => (),
                Err(reason) => eprintln!("Deck {}: {reason}", index + 1),
            }
        }
        messages
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn decks() -> [Deck; 4] {
        std::array::from_fn(|_| Deck {
            loaded: Some(true),
            tempo_slider: Some(0.0),
            tempo_slider_enabled: Some(true),
            ..Deck::default()
        })
    }
    fn value(messages: &[OscMessage]) -> f32 {
        let OscType::Float(v) = messages[0].args[0] else {
            panic!()
        };
        v
    }
    #[test]
    fn mapping_direction_limits_and_unknown_feedback() {
        let mut tempos = DeckTempos::default();
        let now = Instant::now();
        let mut decks = decks();
        for (i, cc) in [71, 73, 75, 77].into_iter().enumerate() {
            assert_eq!(deck_for_cc(cc), Some(i));
            let messages = tempos.turn(i, 1, &decks[i], now).unwrap();
            assert_eq!(
                messages[0].addr,
                format!("/AutoPilot/Deck/{}/TempoSlider", i + 1)
            );
            assert_eq!(value(&messages), STEP);
        }
        assert_eq!(deck_for_cc(72), None);
        tempos.cancel();
        decks[0].tempo_slider = Some(-0.99);
        assert_eq!(value(&tempos.turn(0, 64, &decks[0], now).unwrap()), -1.0);
        decks[1].tempo_slider = Some(0.99);
        assert_eq!(value(&tempos.turn(1, 63, &decks[1], now).unwrap()), 1.0);
        decks[2].tempo_slider_enabled = Some(false);
        assert!(tempos.turn(2, 1, &decks[2], now).is_err());
        assert!(tempos.turn(3, 1, &Deck::default(), now).is_err());
    }
    #[test]
    fn acknowledgements_external_changes_and_timeouts() {
        let mut tempos = DeckTempos::default();
        let now = Instant::now();
        let old = decks();
        let mut next = old.clone();
        tempos.turn(0, 1, &old[0], now).unwrap();
        assert!(tempos.turn(0, 2, &old[0], now).unwrap().is_empty());
        next[0].tempo_slider = Some(STEP);
        tempos.observe(&old, &next);
        assert!((value(&tempos.poll(&next, now)) - 0.015).abs() < 0.0001);
        tempos.turn(0, 10, &next[0], now).unwrap();
        let mut external = next.clone();
        external[0].tempo_slider = Some(0.2);
        tempos.observe(&next, &external);
        assert!(tempos.poll(&external, now).is_empty());
        tempos.turn(0, 1, &external[0], now).unwrap();
        tempos.turn(0, 10, &external[0], now).unwrap();
        assert!(tempos.poll_one(0, &external[0], now + TIMEOUT).is_err());
        assert!(tempos.poll(&external, now + TIMEOUT).is_empty());
    }
    #[test]
    fn track_changes_and_locks_cancel_queued_changes() {
        let mut tempos = DeckTempos::default();
        let now = Instant::now();
        let old = decks();
        for (i, deck) in old.iter().enumerate() {
            tempos.turn(i, 1, deck, now).unwrap();
            tempos.turn(i, 10, deck, now).unwrap();
        }
        let mut next = old.clone();
        next[0].loaded = Some(false);
        next[1].title = "New track".into();
        next[2].tempo_slider_enabled = Some(false);
        next[3].tempo_slider = None;
        tempos.observe(&old, &next);
        assert!(tempos.poll(&old, now).is_empty());
    }
}
