use rosc::{OscMessage, OscType};

pub const DIAL: u8 = 14;
pub const PLAYLIST_BUTTON: u8 = 3;
pub const TRACK_BUTTON: u8 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Playlists,
    Tracks,
}

#[derive(Default)]
pub struct Browser {
    pub pane: Option<Pane>,
    held: [bool; 2],
}

fn message(name: &str) -> OscMessage {
    OscMessage {
        addr: format!("/AutoPilot/Browser/{name}"),
        args: vec![OscType::Int(1)],
    }
}

/// Push 2 accumulates detents in signed seven-bit two's-complement CC values.
/// No additional acceleration or scaling is applied.
pub fn relative_steps(value: u8) -> Option<i8> {
    match value {
        0..=63 => Some(value as i8),
        64..=127 => Some((i16::from(value) - 128) as i8),
        _ => None,
    }
}

impl Browser {
    pub fn control(&mut self, cc: u8, value: u8) -> Result<Vec<OscMessage>, &'static str> {
        if value > 127 {
            return Err("Invalid MIDI CC value");
        }
        if matches!(cc, PLAYLIST_BUTTON | TRACK_BUTTON) {
            let index = usize::from(cc == TRACK_BUTTON);
            let pressed = value != 0;
            if self.held[index] == pressed {
                return Ok(vec![]);
            }
            self.held[index] = pressed;
            if !pressed {
                return Ok(vec![]);
            }
            self.pane = Some(if index == 0 {
                Pane::Playlists
            } else {
                Pane::Tracks
            });
            return Ok(vec![message(if index == 0 { "Left" } else { "Right" })]);
        }
        if cc != DIAL {
            return Ok(vec![]);
        }
        let steps = relative_steps(value).ok_or("Invalid relative encoder value")?;
        if steps == 0 {
            return Ok(vec![]);
        }
        let pane = self
            .pane
            .ok_or("Select Playlists (Tap Tempo) or Tracks (Metronome) before turning the dial")?;
        // Reassert the requested pane before movement, including after mouse navigation.
        let mut commands = vec![message(match pane {
            Pane::Playlists => "Left",
            Pane::Tracks => "Right",
        })];
        for _ in 0..steps.unsigned_abs() {
            commands.push(message(if steps > 0 { "Down" } else { "Up" }));
        }
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_decoder_covers_full_seven_bit_range() {
        for value in 0..=127 {
            assert_eq!(
                relative_steps(value).unwrap() as i16,
                if value < 64 {
                    value as i16
                } else {
                    value as i16 - 128
                }
            );
        }
        assert_eq!(relative_steps(255), None);
    }
    #[test]
    fn pane_buttons_are_direct_press_only_and_debounced() {
        let mut browser = Browser::default();
        for (cc, pane, name) in [
            (PLAYLIST_BUTTON, Pane::Playlists, "Left"),
            (TRACK_BUTTON, Pane::Tracks, "Right"),
        ] {
            assert_eq!(browser.control(cc, 127).unwrap(), vec![message(name)]);
            assert_eq!(browser.pane, Some(pane));
            assert!(browser.control(cc, 127).unwrap().is_empty());
            assert!(browser.control(cc, 0).unwrap().is_empty());
            assert_eq!(browser.control(cc, 127).unwrap(), vec![message(name)]);
            browser.control(cc, 0).unwrap();
        }
    }
    #[test]
    fn detents_preserve_direction_and_accumulated_steps_without_acceleration() {
        let mut browser = Browser::default();
        browser.control(TRACK_BUTTON, 127).unwrap();
        for (value, count, direction) in [
            (1, 1, "Down"),
            (3, 3, "Down"),
            (127, 1, "Up"),
            (124, 4, "Up"),
            (64, 64, "Up"),
        ] {
            let commands = browser.control(DIAL, value).unwrap();
            assert_eq!(commands.len(), count + 1);
            assert_eq!(commands[0], message("Right"));
            assert!(
                commands[1..]
                    .iter()
                    .all(|command| *command == message(direction))
            );
        }
        browser.control(PLAYLIST_BUTTON, 127).unwrap();
        assert_eq!(
            browser.control(DIAL, 1).unwrap(),
            vec![message("Left"), message("Down")]
        );
    }
    #[test]
    fn no_implicit_pane_and_unrelated_controls_do_nothing() {
        let mut browser = Browser::default();
        assert!(browser.control(DIAL, 1).is_err());
        assert!(browser.control(DIAL, 0).unwrap().is_empty());
        assert!(browser.control(15, 1).unwrap().is_empty());
        assert_eq!(browser.pane, None);
    }
}
