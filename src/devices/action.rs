//! Semantic actions available to controller modules. OSC spelling lives here.
use rosc::{OscMessage, OscType};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckId(usize);
impl DeckId {
    pub fn new(number: usize) -> Option<Self> {
        (1..=4).contains(&number).then_some(Self(number))
    }
    pub fn number(self) -> usize {
        self.0
    }
    pub fn index(self) -> usize {
        self.0 - 1
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Trigger {
    PlayPause,
    Loop,
    LoopHalf,
    LoopDouble,
    SeekBack,
    SeekForward,
    Sync,
    Master,
}
impl Trigger {
    fn path(self) -> &'static str {
        match self {
            Self::PlayPause => "PlayPause",
            Self::Loop => "Loop",
            Self::LoopHalf => "LoopIn",
            Self::LoopDouble => "LoopOut",
            Self::SeekBack => "SkipBarBack",
            Self::SeekForward => "SkipBarForward",
            Self::Sync => "TempoSync",
            Self::Master => "TempoMaster",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Hold {
    Cue,
    PhaseMinus,
    PhasePlus,
}
impl Hold {
    fn path(self) -> &'static str {
        match self {
            Self::Cue => "Cue",
            Self::PhaseMinus => "PhaseMinus",
            Self::PhasePlus => "PhasePlus",
        }
    }
}
#[derive(Clone, Debug)]
pub enum LocalAction {
    MidiEject { deck: DeckId },
}
#[derive(Clone, Debug)]
pub enum Action {
    Local(LocalAction),
    Trigger(DeckId, Trigger),
    Hold(DeckId, Hold, bool),
    HotCue {
        deck: DeckId,
        cue: u8,
        pressed: bool,
    },
    TempoSlider(DeckId, f32),
    WaveformSeek(DeckId, f32),
    /// Compatibility adapter for existing mappings. New drivers should use typed actions.
    Legacy(OscMessage),
}
impl Action {
    pub fn from_message(message: OscMessage) -> Self {
        if let Some(path) = message.addr.strip_prefix("/AutoPilot/Deck/")
            && let Some((number, path)) = path.split_once('/')
            && let Some(deck) = number.parse::<usize>().ok().and_then(DeckId::new)
        {
            match (path, message.args.as_slice()) {
                ("HotCue", [OscType::Int(cue @ 1..=8), OscType::Int(pressed @ 0..=1)]) => {
                    return Self::HotCue {
                        deck,
                        cue: *cue as u8,
                        pressed: *pressed == 1,
                    };
                }
                ("TempoSlider", [OscType::Float(v)]) => return Self::TempoSlider(deck, *v),
                ("WaveformSeek", [OscType::Float(v)]) => return Self::WaveformSeek(deck, *v),
                ("Cue" | "PhaseMinus" | "PhasePlus", [OscType::Int(pressed @ 0..=1)]) => {
                    return Self::Hold(
                        deck,
                        match path {
                            "Cue" => Hold::Cue,
                            "PhaseMinus" => Hold::PhaseMinus,
                            _ => Hold::PhasePlus,
                        },
                        *pressed == 1,
                    );
                }
                (path, [OscType::Int(1)]) => {
                    let action = match path {
                        "PlayPause" => Some(Trigger::PlayPause),
                        "Loop" => Some(Trigger::Loop),
                        "LoopIn" => Some(Trigger::LoopHalf),
                        "LoopOut" => Some(Trigger::LoopDouble),
                        "SkipBarBack" => Some(Trigger::SeekBack),
                        "SkipBarForward" => Some(Trigger::SeekForward),
                        "TempoSync" => Some(Trigger::Sync),
                        "TempoMaster" => Some(Trigger::Master),
                        _ => None,
                    };
                    if let Some(action) = action {
                        return Self::Trigger(deck, action);
                    }
                }
                _ => (),
            }
        }
        Self::Legacy(message)
    }
    pub fn release(&self) -> bool {
        match self {
            Self::Hold(_, _, false) | Self::HotCue { pressed: false, .. } => true,
            Self::Legacy(m) => {
                let Some(path) = m.addr.strip_prefix("/AutoPilot/Deck/") else {
                    return false;
                };
                let Some((deck, route)) = path.split_once('/') else {
                    return false;
                };
                if deck.parse::<usize>().ok().and_then(DeckId::new).is_none() {
                    return false;
                }
                matches!(
                    (route, m.args.as_slice()),
                    ("Cue" | "PhaseMinus" | "PhasePlus", [OscType::Int(0)])
                        | ("HotCue", [OscType::Int(1..=8), OscType::Int(0)])
                )
            }
            _ => false,
        }
    }
    pub fn message(self) -> Option<OscMessage> {
        let make = |deck: DeckId, path: &str, args| OscMessage {
            addr: format!("/AutoPilot/Deck/{}/{path}", deck.number()),
            args,
        };
        Some(match self {
            Self::Trigger(deck, action) => make(deck, action.path(), vec![OscType::Int(1)]),
            Self::Hold(deck, action, pressed) => {
                make(deck, action.path(), vec![OscType::Int(i32::from(pressed))])
            }
            Self::HotCue { deck, cue, pressed } if (1..=8).contains(&cue) => make(
                deck,
                "HotCue",
                vec![OscType::Int(cue.into()), OscType::Int(i32::from(pressed))],
            ),
            Self::HotCue { .. } => return None,
            Self::TempoSlider(deck, value)
                if value.is_finite() && (-1.0..=1.0).contains(&value) =>
            {
                make(deck, "TempoSlider", vec![OscType::Float(value)])
            }
            Self::TempoSlider(..) => return None,
            Self::WaveformSeek(deck, value)
                if value.is_finite() && (0.0..=1.0).contains(&value) =>
            {
                make(deck, "WaveformSeek", vec![OscType::Float(value)])
            }
            Self::WaveformSeek(..) => return None,
            Self::Legacy(message) => message,
            Self::Local(_) => return None,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_values_never_form_commands_and_cleanup_only_releases() {
        assert!(DeckId::new(0).is_none());
        assert!(DeckId::new(5).is_none());
        let d = DeckId::new(1).unwrap();
        assert!(Action::TempoSlider(d, f32::NAN).message().is_none());
        for value in [f32::NAN, -0.01, 1.01] {
            assert!(Action::WaveformSeek(d, value).message().is_none());
        }
        assert!(
            Action::HotCue {
                deck: d,
                cue: 9,
                pressed: true
            }
            .message()
            .is_none()
        );
        assert!(!Action::Trigger(d, Trigger::PlayPause).release());
        assert!(Action::Hold(d, Hold::Cue, false).release());
    }
    #[test]
    fn typed_actions_preserve_existing_routes() {
        let d = DeckId::new(4).unwrap();
        for (action, path) in [
            (Trigger::PlayPause, "PlayPause"),
            (Trigger::Loop, "Loop"),
            (Trigger::LoopHalf, "LoopIn"),
            (Trigger::LoopDouble, "LoopOut"),
            (Trigger::SeekBack, "SkipBarBack"),
            (Trigger::SeekForward, "SkipBarForward"),
            (Trigger::Sync, "TempoSync"),
            (Trigger::Master, "TempoMaster"),
        ] {
            assert_eq!(
                Action::Trigger(d, action).message().unwrap().addr,
                format!("/AutoPilot/Deck/4/{path}")
            );
        }
        for hold in [Hold::Cue, Hold::PhaseMinus, Hold::PhasePlus] {
            assert!(Action::Hold(d, hold, false).release());
        }
    }
}
