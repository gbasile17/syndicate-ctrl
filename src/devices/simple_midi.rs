//! Minimal working module: two configurable notes, no private transport code.
use super::{
    Context, Driver, Registration, Reset,
    action::{Action, DeckId, Hold, Trigger},
    profile::{InputProfile, PortMatch, channel_one},
};
use crate::config::ControllerConfig;
use anyhow::{Result, ensure};
use serde::Deserialize;
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Options {
    play_note: u8,
    cue_note: u8,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            play_note: 60,
            cue_note: 61,
        }
    }
}
struct Simple {
    deck: DeckId,
    options: Options,
    held: [bool; 2],
    cue_active: bool,
}
impl Driver for Simple {
    fn input(&mut self, [status, note, value]: [u8; 3], ctx: &Context<'_>) -> Vec<Action> {
        if !matches!(status, 0x80 | 0x90) {
            return vec![];
        }
        let index = if note == self.options.play_note {
            0
        } else if note == self.options.cue_note {
            1
        } else {
            return vec![];
        };
        let pressed = status == 0x90 && value != 0;
        if self.held[index] == pressed {
            return vec![];
        }
        self.held[index] = pressed;
        if !pressed {
            if index == 1 && self.cue_active {
                self.cue_active = false;
                return vec![Action::Hold(self.deck, Hold::Cue, false)];
            }
            return vec![];
        }
        let deck = &ctx.state.decks[self.deck.index()];
        if !ctx.ready
            || deck.loaded != Some(true)
            || deck.playing.is_none()
            || deck.play_pending != Some(false)
        {
            return vec![];
        }
        if index == 0 {
            vec![Action::Trigger(self.deck, Trigger::PlayPause)]
        } else {
            self.cue_active = true;
            vec![Action::Hold(self.deck, Hold::Cue, true)]
        }
    }
    fn reset(&mut self, _: Reset) -> Vec<Action> {
        self.held = [false; 2];
        let active = std::mem::take(&mut self.cue_active);
        if active {
            vec![Action::Hold(self.deck, Hold::Cue, false)]
        } else {
            vec![]
        }
    }
    fn detail(&self) -> String {
        format!(
            "Deck {} · play note {} / cue note {}",
            self.deck.number(),
            self.options.play_note,
            self.options.cue_note
        )
    }
}
pub fn register(index: usize, config: &ControllerConfig) -> Result<Registration> {
    let name = config
        .input_name
        .as_ref()
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("simple-midi requires input_name"))?;
    let options: Options = config.options.clone().try_into()?;
    ensure!(
        options.play_note <= 127
            && options.cue_note <= 127
            && options.play_note != options.cue_note,
        "simple-midi needs two distinct notes in 0–127"
    );
    ensure!(
        config.output_id.is_none(),
        "simple-midi has no LED output; remove output_id"
    );
    let deck = DeckId::new(config.initial_deck)
        .ok_or_else(|| anyhow::anyhow!("initial_deck must be 1–4"))?;
    Ok(Registration {
        key: format!("controller{}", index + 1),
        label: format!("Simple MIDI {}", index + 1),
        input: InputProfile {
            ports: PortMatch::Exact(name.clone()),
            decode: channel_one,
            bind_first: false,
        },
        input_id: config.input_id.clone(),
        output: None,
        output_id: None,
        driver: Box::new(Simple {
            deck,
            options,
            held: [false; 2],
            cue_active: false,
        }),
        service: None,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn example_handles_debounce_release_and_offline_input() {
        let mut driver = Simple {
            deck: DeckId::new(1).unwrap(),
            options: Options::default(),
            held: [false; 2],
            cue_active: false,
        };
        let mut state = crate::feedback::State::default();
        state.decks[0].loaded = Some(true);
        state.decks[0].playing = Some(false);
        state.decks[0].play_pending = Some(false);
        let mut ctx = Context {
            state: &state,
            ready: true,
            now: std::time::Instant::now(),
            flash: true,
        };
        assert_eq!(driver.input([0x90, 61, 127], &ctx).len(), 1);
        assert!(driver.input([0x90, 61, 127], &ctx).is_empty());
        assert!(driver.reset(Reset::InputChanged)[0].release());
        assert!(driver.reset(Reset::Shutdown).is_empty());
        ctx.ready = false;
        assert!(driver.input([0x90, 60, 127], &ctx).is_empty());
        ctx.ready = true;
        assert!(driver.input([0x90, 60, 127], &ctx).is_empty());
        driver.input([0x80, 60, 0], &ctx);
        assert_eq!(driver.input([0x90, 60, 127], &ctx).len(), 1);
    }
}
