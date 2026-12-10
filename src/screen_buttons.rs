use crate::feedback::Deck;
use rosc::{OscMessage, OscType};
use std::time::{Duration, Instant};

pub const FIRST_BUTTON: u8 = 20;
pub const LAST_BUTTON: u8 = 27;
const EJECT_HOLD: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldStage {
    Holding,
    Ready,
}

struct Arm {
    started: Instant,
    title: String,
    artist: String,
}
impl Arm {
    fn matches(&self, deck: &Deck) -> bool {
        deck.loaded == Some(true) && self.title == deck.title && self.artist == deck.artist
    }
}

#[derive(Default)]
pub struct ScreenButtons {
    held: [bool; 8],
    arms: [Option<Arm>; 4],
    eject_addresses: Option<[String; 4]>,
    midi_enabled: bool,
    midi_requests: [bool; 4],
}
impl ScreenButtons {
    pub fn new(eject_addresses: Option<[String; 4]>, midi_enabled: bool) -> Self {
        Self {
            eject_addresses,
            midi_enabled,
            ..Self::default()
        }
    }
    pub fn eject_enabled(&self) -> bool {
        self.eject_addresses.is_some() || self.midi_enabled
    }
    pub fn cancel_holds(&mut self) {
        self.arms = Default::default();
        self.midi_requests = [false; 4];
    }
    pub fn take_midi_ejects(&mut self) -> Vec<usize> {
        let requests = std::mem::take(&mut self.midi_requests);
        requests
            .into_iter()
            .enumerate()
            .filter_map(|(deck, requested)| requested.then_some(deck))
            .collect()
    }

    pub fn stages(&mut self, now: Instant, decks: &[Deck; 4]) -> [Option<HoldStage>; 4] {
        std::array::from_fn(|index| {
            if self.arms[index]
                .as_ref()
                .is_some_and(|arm| !arm.matches(&decks[index]))
            {
                self.arms[index] = None;
            }
            self.arms[index].as_ref().map(|arm| {
                if now.duration_since(arm.started) >= EJECT_HOLD {
                    HoldStage::Ready
                } else {
                    HoldStage::Holding
                }
            })
        })
    }

    pub fn control(
        &mut self,
        cc: u8,
        value: u8,
        now: Instant,
        decks: &[Deck; 4],
    ) -> Result<Vec<OscMessage>, &'static str> {
        if !(FIRST_BUTTON..=LAST_BUTTON).contains(&cc) || value > 127 {
            return Ok(vec![]);
        }
        let index = usize::from(cc - FIRST_BUTTON);
        let deck = index / 2;
        let pressed = value != 0;
        if pressed == self.held[index] {
            return Ok(vec![]);
        }
        self.held[index] = pressed;
        if index.is_multiple_of(2) {
            if !pressed {
                return Ok(vec![]);
            }
            self.arms[deck] = None;
            return Ok(vec![OscMessage {
                addr: format!("/AutoPilot/Browser/L{}", deck + 1),
                args: vec![OscType::Int(1)],
            }]);
        }
        if !self.eject_enabled() {
            return Err("Eject disabled: enable eject_midi or configure verified eject_addresses");
        }
        if pressed {
            if decks[deck].loaded != Some(true) {
                return Err("Eject requires a loaded deck confirmed by feedback");
            }
            self.arms[deck] = Some(Arm {
                started: now,
                title: decks[deck].title.clone(),
                artist: decks[deck].artist.clone(),
            });
            return Ok(vec![]);
        }
        let Some(arm) = self.arms[deck].take() else {
            return Ok(vec![]);
        };
        // Act on release, not on a timer: unplugging the controller cannot complete a hold.
        if arm.matches(&decks[deck]) && now.duration_since(arm.started) >= EJECT_HOLD {
            if let Some(addresses) = &self.eject_addresses {
                Ok(vec![OscMessage {
                    addr: addresses[deck].clone(),
                    args: vec![OscType::Int(1)],
                }])
            } else {
                self.midi_requests[deck] = true;
                Ok(vec![])
            }
        } else {
            Ok(vec![])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn loaded() -> [Deck; 4] {
        std::array::from_fn(|_| Deck {
            loaded: Some(true),
            title: "Test track".into(),
            ..Deck::default()
        })
    }
    fn configured() -> ScreenButtons {
        ScreenButtons::new(
            Some(std::array::from_fn(|i| {
                format!("/test/deck/{}/eject", i + 1)
            })),
            false,
        )
    }
    #[test]
    fn midi_eject_is_queued_once_only_after_valid_hold_and_release() {
        let mut buttons = ScreenButtons::new(None, true);
        let decks = loaded();
        let now = Instant::now();
        for deck in 0..4 {
            buttons
                .control(21 + deck as u8 * 2, 127, now, &decks)
                .unwrap();
            assert!(buttons.take_midi_ejects().is_empty());
            buttons.stages(now + EJECT_HOLD, &decks);
            assert!(buttons.take_midi_ejects().is_empty());
            assert!(
                buttons
                    .control(21 + deck as u8 * 2, 0, now + EJECT_HOLD, &decks)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(buttons.take_midi_ejects(), vec![deck]);
            assert!(buttons.take_midi_ejects().is_empty());
        }
        buttons.control(21, 127, now, &decks).unwrap();
        buttons
            .control(21, 0, now + Duration::from_millis(100), &decks)
            .unwrap();
        assert!(buttons.take_midi_ejects().is_empty());
    }
    #[test]
    fn loads_pair_with_each_deck_once_per_press() {
        let mut buttons = ScreenButtons::default();
        let decks = loaded();
        let now = Instant::now();
        for deck in 0..4 {
            let cc = 20 + deck * 2;
            let messages = buttons.control(cc, 127, now, &decks).unwrap();
            assert_eq!(messages.len(), 1);
            assert_eq!(
                messages[0].addr,
                format!("/AutoPilot/Browser/L{}", deck + 1)
            );
            assert!(buttons.control(cc, 127, now, &decks).unwrap().is_empty());
            assert!(buttons.control(cc, 0, now, &decks).unwrap().is_empty());
        }
    }
    #[test]
    fn eject_requires_configuration_and_hold_then_release() {
        let now = Instant::now();
        let decks = loaded();
        assert!(
            ScreenButtons::default()
                .control(21, 127, now, &decks)
                .is_err()
        );
        let mut buttons = configured();
        for deck in 0..4 {
            let cc = 21 + deck * 2;
            assert!(buttons.control(cc, 127, now, &decks).unwrap().is_empty());
            assert_eq!(
                buttons.stages(now, &decks)[deck as usize],
                Some(HoldStage::Holding)
            );
            assert_eq!(
                buttons.stages(now + EJECT_HOLD, &decks)[deck as usize],
                Some(HoldStage::Ready)
            );
            let messages = buttons.control(cc, 0, now + EJECT_HOLD, &decks).unwrap();
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].addr, format!("/test/deck/{}/eject", deck + 1));
            assert!(
                buttons
                    .control(cc, 0, now + EJECT_HOLD, &decks)
                    .unwrap()
                    .is_empty()
            );
        }
    }
    #[test]
    fn short_hold_track_change_and_feedback_loss_cancel_eject() {
        let now = Instant::now();
        let mut decks = loaded();
        let mut buttons = configured();
        buttons.control(21, 127, now, &decks).unwrap();
        assert!(
            buttons
                .control(21, 0, now + Duration::from_millis(999), &decks)
                .unwrap()
                .is_empty()
        );
        buttons.control(21, 127, now, &decks).unwrap();
        decks[0].title = "Different track".into();
        assert!(
            buttons
                .control(21, 0, now + EJECT_HOLD, &decks)
                .unwrap()
                .is_empty()
        );
        buttons.control(21, 127, now, &decks).unwrap();
        buttons.cancel_holds();
        assert!(
            buttons
                .control(21, 0, now + EJECT_HOLD, &decks)
                .unwrap()
                .is_empty()
        );
        buttons.control(21, 127, now, &decks).unwrap();
        decks[0].loaded = Some(false);
        assert_eq!(buttons.stages(now + EJECT_HOLD, &decks)[0], None);
    }
    #[test]
    fn loading_same_deck_cancels_eject_hold() {
        let now = Instant::now();
        let decks = loaded();
        let mut buttons = configured();
        buttons.control(21, 127, now, &decks).unwrap();
        buttons.control(20, 127, now, &decks).unwrap();
        assert!(
            buttons
                .control(21, 0, now + EJECT_HOLD, &decks)
                .unwrap()
                .is_empty()
        );
    }
}
