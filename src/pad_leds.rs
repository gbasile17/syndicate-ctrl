use crate::feedback::State;
use anyhow::{Result, anyhow, bail};
use midir::{MidiOutput, MidiOutputConnection};
use std::time::Instant;

// Slots 16..23: cue colors; 24..30: controls; 32..39: cue press highlights.
const CONTROL_COLORS: [(u8, [u8; 3]); 7] = [
    (24, [0, 180, 40]),
    (25, [180, 0, 0]),
    (26, [255, 130, 0]),
    (27, [3, 8, 20]),
    (28, [0, 100, 255]),
    (29, [160, 0, 255]),
    (30, [255, 210, 40]),
];
pub fn palette_message(index: u8, rgb: [u8; 3]) -> Vec<u8> {
    let mut bytes = vec![0xf0, 0x00, 0x21, 0x1d, 0x01, 0x01, 0x03, index];
    for value in rgb {
        bytes.extend([value & 0x7f, value >> 7]);
    }
    bytes.extend([0, 0, 0xf7]);
    bytes
}

pub fn cue_notes(state: &State) -> Vec<[u8; 3]> {
    let mut messages = Vec::with_capacity(32);
    for (deck, data) in state.decks.iter().enumerate() {
        for cue in 0..8 {
            let color = data.cues.map_or(0, |colors| colors[cue]);
            let index = if color != 0 && state.palette[usize::from(color - 1)].is_some() {
                if data.cue_pressed[cue] {
                    31 + color
                } else {
                    15 + color
                }
            } else {
                0
            };
            messages.push([0x90, 92 - deck as u8 * 16 + cue as u8, index]);
        }
    }
    messages
}

fn output_notes(state: &State) -> Vec<[u8; 3]> {
    let mut notes = cue_notes(state);
    for (index, deck) in state.decks.iter().enumerate() {
        let color = if deck.loaded == Some(false) {
            0
        } else if deck.play_pending == Some(true) {
            26 // Amber: waiting for quantized start.
        } else {
            match deck.playing {
                Some(true) => 24,
                Some(false) => 25,
                None => 0,
            }
        };
        notes.push([0x90, 84 - index as u8 * 16, color]);
    }
    for (index, deck) in state.decks.iter().enumerate() {
        let intent = &state.intent[index];
        let requested = |confirmed: Option<bool>, request: Option<bool>| match confirmed {
            Some(true) => 24,
            Some(false) => 27,
            None if request == Some(true) => 26, // Amber means requested, not confirmed.
            None => 27,
        };
        let seek_color = if deck.playing.is_some() && deck.play_pending == Some(false) {
            28
        } else {
            0
        };
        let colors = if deck.loaded != Some(true) {
            [0; 7]
        } else {
            [
                match deck.loop_active {
                    Some(true) => 29,
                    Some(false) => 28,
                    None => 0,
                },
                if deck.loop_active == Some(true) {
                    30
                } else {
                    0
                },
                if deck.loop_active == Some(true) {
                    30
                } else {
                    0
                },
                seek_color,
                seek_color,
                if intent.master { 26 } else { 27 },
                requested(deck.synced, None),
            ]
        };
        for (column, color) in colors.into_iter().enumerate() {
            notes.push([0x90, 85 - index as u8 * 16 + column as u8, color]);
        }
    }
    notes
}

fn hardware_messages(state: &State) -> Vec<[u8; 3]> {
    use crate::browser::{PLAYLIST_BUTTON, Pane, TRACK_BUTTON};
    let mut messages = output_notes(state);
    for (cc, pane) in [
        (PLAYLIST_BUTTON, Pane::Playlists),
        (TRACK_BUTTON, Pane::Tracks),
    ] {
        messages.push([
            0xb0,
            cc,
            if state.browser_pane == Some(pane) {
                127
            } else {
                0
            },
        ]);
    }
    for (deck, data) in state.decks.iter().enumerate() {
        messages.push([
            0xb0,
            20 + deck as u8 * 2,
            if data.loaded.is_some() { 27 } else { 0 },
        ]);
        let eject = if !state.eject_enabled || data.loaded != Some(true) {
            0
        } else {
            match state.eject_hold[deck] {
                Some(crate::screen_buttons::HoldStage::Holding) => 26,
                Some(crate::screen_buttons::HoldStage::Ready) => 122,
                None => 25,
            }
        };
        messages.push([0xb0, 21 + deck as u8 * 2, eject]);
    }
    messages
}

/// Blink only the audible cue section. Held-pad highlights take priority.
fn animated_messages(state: &State, blink_on: bool) -> Vec<[u8; 3]> {
    let mut messages = hardware_messages(state);
    if !blink_on {
        for (deck_index, deck) in state.decks.iter().enumerate() {
            if deck.loaded == Some(true)
                && deck.playing == Some(true)
                && deck.play_pending != Some(true)
                && let Some(cue @ 1..=8) = deck.current_cue
                && !deck.cue_pressed[usize::from(cue - 1)]
            {
                messages[deck_index * 8 + usize::from(cue - 1)][2] = 0;
            }
        }
    }
    messages
}

fn highlight(rgb: [u8; 3]) -> [u8; 3] {
    rgb.map(|value| value + (255 - value) / 3)
}

pub struct PadLeds {
    connection: MidiOutputConnection,
    previous: Option<State>,
    previous_messages: Vec<[u8; 3]>,
    blink_epoch: Instant,
}
impl PadLeds {
    pub fn open(name: &str) -> Result<Self> {
        let output = MidiOutput::new("synctl cue colors")?;
        let ports: Vec<_> = output
            .ports()
            .into_iter()
            .filter(|p| output.port_name(p).is_ok_and(|n| n == name))
            .collect();
        if ports.len() != 1 {
            bail!("Expected one output named {name:?}; found {}", ports.len());
        }
        Ok(Self {
            connection: output
                .connect(&ports[0], "synctl cue colors")
                .map_err(|e| anyhow!(e.to_string()))?,
            previous: None,
            previous_messages: vec![],
            blink_epoch: Instant::now(),
        })
    }
    pub fn update(&mut self, state: &State) -> Result<()> {
        if self.previous.is_none() {
            for (slot, rgb) in CONTROL_COLORS {
                self.connection.send(&palette_message(slot, rgb))?;
            }
        }
        for (slot, color) in state.palette.iter().enumerate() {
            if let Some(rgb) = color
                && self
                    .previous
                    .as_ref()
                    .is_none_or(|old| old.palette[slot] != *color)
            {
                self.connection
                    .send(&palette_message(16 + slot as u8, *rgb))?;
                self.connection
                    .send(&palette_message(32 + slot as u8, highlight(*rgb)))?;
            }
        }
        // Fixed two flashes per second, independent of USB redraws and OSC update rate.
        let blink_on = self.blink_epoch.elapsed().as_millis() % 500 < 250;
        let notes = animated_messages(state, blink_on);
        for (index, note) in notes.iter().enumerate() {
            // Resend on palette changes too; this reapplies colors without a global reapply command.
            if self.previous_messages.get(index) != Some(note)
                || self
                    .previous
                    .as_ref()
                    .is_none_or(|old| old.palette != state.palette)
            {
                self.connection.send(note)?;
            }
        }
        self.previous_messages = notes;
        self.previous = Some(state.clone());
        Ok(())
    }
}
impl Drop for PadLeds {
    fn drop(&mut self) {
        for message in hardware_messages(&State::default()) {
            let _ = self.connection.send(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sysex_encodes_eight_bit_rgb_as_seven_bit_bytes() {
        let bytes = palette_message(23, [255, 128, 0]);
        assert_eq!(
            bytes,
            vec![
                0xf0, 0, 0x21, 0x1d, 1, 1, 3, 23, 127, 1, 0, 1, 0, 0, 0, 0, 0xf7
            ]
        );
        assert!(bytes[1..bytes.len() - 1].iter().all(|b| *b < 128));
    }
    #[test]
    fn transport_leds_require_feedback() {
        assert_eq!(CONTROL_COLORS[0], (24, [0, 180, 40]));
        assert_eq!(CONTROL_COLORS[1], (25, [180, 0, 0]));
        assert_eq!(CONTROL_COLORS[2], (26, [255, 130, 0]));
        let mut state = State::default();
        assert_eq!(
            &output_notes(&state)[32..36],
            &[[0x90, 84, 0], [0x90, 68, 0], [0x90, 52, 0], [0x90, 36, 0]]
        );
        state.decks[0].playing = Some(true);
        assert_eq!(output_notes(&state)[32][2], 24);
        state.decks[0].play_pending = Some(true);
        assert_eq!(output_notes(&state)[32][2], 26);
        state.decks[0].play_pending = Some(false);
        state.decks[0].playing = Some(false);
        assert_eq!(output_notes(&state)[32][2], 25);
        state.decks[0].loaded = Some(false);
        assert_eq!(output_notes(&state)[32][2], 0);
    }
    #[test]
    fn full_grid_is_unique_and_loop_leds_follow_state() {
        let mut state = State::default();
        let notes = output_notes(&state);
        assert_eq!(notes.len(), 64);
        let mut ids: Vec<_> = notes.iter().map(|message| message[1]).collect();
        ids.sort();
        assert_eq!(ids, (36..=99).collect::<Vec<_>>());
        assert!(notes.iter().all(|message| message[2] == 0));
        state.decks[0].loaded = Some(true);
        state.decks[0].loop_active = Some(false);
        let color = |state: &State, note| {
            output_notes(state)
                .into_iter()
                .find(|m| m[1] == note)
                .unwrap()[2]
        };
        assert_eq!(color(&state, 85), 28);
        assert_eq!(color(&state, 86), 0);
        state.decks[0].loop_active = Some(true);
        assert_eq!(color(&state, 85), 29);
        assert_eq!(color(&state, 86), 30);
        assert_eq!(color(&state, 87), 30);
        assert_eq!(CONTROL_COLORS[6], (30, [255, 210, 40]));
        state.decks[0].playing = Some(true);
        assert_eq!(color(&state, 88), 0);
        assert_eq!(color(&state, 89), 0);
    }
    #[test]
    fn seek_keys_are_blue_paused_or_playing_and_dark_while_pending() {
        let mut state = State::default();
        state.decks[0].loaded = Some(true);
        state.decks[0].playing = Some(false);
        state.decks[0].play_pending = Some(false);
        for note in [88, 89] {
            assert_eq!(
                output_notes(&state)
                    .into_iter()
                    .find(|m| m[1] == note)
                    .unwrap()[2],
                28
            );
        }
        state.decks[0].playing = Some(true);
        for note in [88, 89] {
            assert_eq!(
                output_notes(&state)
                    .into_iter()
                    .find(|m| m[1] == note)
                    .unwrap()[2],
                28
            );
        }
        state.decks[0].play_pending = Some(true);
        for note in [88, 89] {
            assert_eq!(
                output_notes(&state)
                    .into_iter()
                    .find(|m| m[1] == note)
                    .unwrap()[2],
                0
            );
        }
        assert_eq!(CONTROL_COLORS[4], (28, [0, 100, 255]));
        assert_eq!(CONTROL_COLORS[5], (29, [160, 0, 255]));
    }
    #[test]
    fn pane_indicator_lights_only_the_requested_button() {
        let mut state = State::default();
        assert_eq!(
            &hardware_messages(&state)[64..66],
            &[[0xb0, 3, 0], [0xb0, 9, 0]]
        );
        state.browser_pane = Some(crate::browser::Pane::Playlists);
        assert_eq!(
            &hardware_messages(&state)[64..66],
            &[[0xb0, 3, 127], [0xb0, 9, 0]]
        );
        state.browser_pane = Some(crate::browser::Pane::Tracks);
        assert_eq!(
            &hardware_messages(&state)[64..66],
            &[[0xb0, 3, 0], [0xb0, 9, 127]]
        );
    }
    #[test]
    fn load_eject_leds_follow_configuration_load_and_hold() {
        let mut state = State::default();
        state.decks[0].loaded = Some(true);
        assert_eq!(
            &hardware_messages(&state)[66..68],
            &[[0xb0, 20, 27], [0xb0, 21, 0]]
        );
        state.eject_enabled = true;
        assert_eq!(hardware_messages(&state)[67], [0xb0, 21, 25]);
        state.eject_hold[0] = Some(crate::screen_buttons::HoldStage::Holding);
        assert_eq!(hardware_messages(&state)[67], [0xb0, 21, 26]);
        state.eject_hold[0] = Some(crate::screen_buttons::HoldStage::Ready);
        assert_eq!(hardware_messages(&state)[67], [0xb0, 21, 122]);
        state.decks[0].loaded = Some(false);
        assert_eq!(
            &hardware_messages(&state)[66..68],
            &[[0xb0, 20, 27], [0xb0, 21, 0]]
        );
    }
    #[test]
    fn playing_section_blinks_without_changing_other_cues_or_buttons() {
        let mut state = State {
            palette: [Some([0, 100, 255]); 8],
            ..State::default()
        };
        for deck in &mut state.decks {
            deck.loaded = Some(true);
            deck.playing = Some(true);
            deck.cues = Some([1; 8]);
            deck.current_cue = Some(3);
        }
        let lit = animated_messages(&state, true);
        let dark = animated_messages(&state, false);
        for index in 0..lit.len() {
            if [2, 10, 18, 26].contains(&index) {
                assert_eq!(lit[index][2], 16);
                assert_eq!(dark[index][2], 0);
            } else {
                assert_eq!(lit[index], dark[index]);
            }
        }
        state.decks[0].playing = Some(false);
        assert_eq!(animated_messages(&state, false)[2][2], 16);
        state.decks[1].cue_pressed[2] = true;
        assert_eq!(animated_messages(&state, false)[10][2], 32);
        state.decks[2].current_cue = Some(4);
        assert_eq!(animated_messages(&state, false)[18][2], 16);
        assert_eq!(animated_messages(&state, false)[19][2], 0);
        state.decks[3].current_cue = None;
        assert_eq!(animated_messages(&state, false)[26][2], 16);
    }
    #[test]
    fn cue_press_highlight_preserves_base_palette() {
        let mut state = State::default();
        state.palette[0] = Some([0, 245, 255]);
        state.decks[0].cues = Some([1; 8]);
        assert_eq!(cue_notes(&state)[0][2], 16);
        state.decks[0].cue_pressed[0] = true;
        assert_eq!(cue_notes(&state)[0][2], 32);
        assert_eq!(highlight([0, 245, 255]), [85, 248, 255]);
        assert_eq!(state.palette[0], Some([0, 245, 255]));
    }
    #[test]
    fn unknown_colors_are_dark_and_assigned_cues_use_palette_slot() {
        let mut state = State::default();
        state.decks[0].cues = Some([8; 8]);
        assert!(cue_notes(&state).iter().all(|m| m[2] == 0));
        state.palette[7] = Some([255, 0, 0]);
        let notes = cue_notes(&state);
        assert_eq!(notes[0], [0x90, 92, 23]);
        assert_eq!(notes[7], [0x90, 99, 23]);
        assert_eq!(notes[31], [0x90, 51, 0]);
    }
}
