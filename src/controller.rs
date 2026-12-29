use crate::{
    browser::Browser,
    deck_tempo::{self, DeckTempos},
    feedback::State,
    screen_buttons::{self, ScreenButtons},
    tempo::{self, MasterTempo},
    volume::{self, Volumes},
};
#[cfg(test)]
use rosc::OscPacket;
use rosc::{OscMessage, OscType};
use std::time::Instant;

/// Physical layout: note 36 is bottom-left; deck 1 occupies the top two rows.
#[derive(Default)]
pub struct Controller {
    held: [u8; 8],
    browser: Browser,
    screen_buttons: ScreenButtons,
    master_tempo: MasterTempo,
    volumes: Volumes,
    deck_tempos: DeckTempos,
    pub state: State,
}

fn command(deck: usize, name: &str, value: i32) -> OscMessage {
    OscMessage {
        addr: format!("/AutoPilot/Deck/{deck}/{name}"),
        args: vec![OscType::Int(value)],
    }
}

impl Controller {
    pub fn new(
        eject_addresses: Option<[String; 4]>,
        master_bpm_step: f32,
        eject_midi: bool,
        volume_step: f32,
    ) -> Self {
        let mut controller = Self {
            screen_buttons: ScreenButtons::new(eject_addresses, eject_midi),
            master_tempo: MasterTempo::new(master_bpm_step),
            volumes: Volumes::new(volume_step),
            ..Self::default()
        };
        controller.refresh_holds(Instant::now());
        controller
    }
    pub fn take_midi_ejects(&mut self) -> Vec<usize> {
        self.screen_buttons.take_midi_ejects()
    }
    pub fn refresh_holds(&mut self, now: Instant) {
        self.state.eject_enabled = self.screen_buttons.eject_enabled();
        self.state.eject_hold = self.screen_buttons.stages(now, &self.state.decks);
    }
    pub fn cancel_pending_controls(&mut self) {
        self.master_tempo.cancel();
        self.volumes.cancel();
        self.deck_tempos.cancel();
        self.screen_buttons.cancel_holds();
        self.refresh_holds(Instant::now());
    }
    pub fn poll_controls(&mut self, now: Instant) -> Result<Vec<OscMessage>, &'static str> {
        let mut messages = self.master_tempo.poll(self.state.master_bpm, now)?;
        let (volume_messages, errors) = self.volumes.poll(&self.state.volumes, now);
        messages.extend(volume_messages);
        messages.extend(self.deck_tempos.poll(&self.state.decks, now));
        for (deck, reason) in errors {
            eprintln!("Volume deck {}: {reason}", deck + 1);
        }
        Ok(messages)
    }
    pub fn control(&mut self, cc: u8, value: u8) -> Result<Vec<OscMessage>, &'static str> {
        if let Some(deck) = deck_tempo::deck_for_cc(cc) {
            return self
                .deck_tempos
                .turn(deck, value, &self.state.decks[deck], Instant::now());
        }
        if let Some(deck) = volume::deck_for_cc(cc) {
            return self
                .volumes
                .turn(deck, value, self.state.volumes[deck], Instant::now());
        }
        if cc == tempo::MASTER_DIAL {
            return self
                .master_tempo
                .turn(value, self.state.master_bpm, Instant::now());
        }
        if (screen_buttons::FIRST_BUTTON..=screen_buttons::LAST_BUTTON).contains(&cc) {
            let now = Instant::now();
            let result = self
                .screen_buttons
                .control(cc, value, now, &self.state.decks);
            self.refresh_holds(now);
            return result;
        }
        let messages = self.browser.control(cc, value)?;
        self.state.browser_pane = self.browser.pane;
        Ok(messages)
    }

    #[cfg(test)]
    pub fn feedback(&mut self, packet: &OscPacket, root: &str) {
        let mut state = self.state.clone();
        state.apply_packet(packet, root);
        self.observe(&state);
    }

    /// Import authoritative application fields without overwriting device-local UI intent.
    pub fn observe(&mut self, state: &State) {
        let previous_bpm = self.state.master_bpm;
        let previous_volumes = self.state.volumes;
        let previous_cues = self.state.decks.each_ref().map(|deck| deck.current_cue);
        let previous_decks = self.state.decks.clone();
        self.state.master_bpm = state.master_bpm;
        self.state.volumes = state.volumes;
        self.state.palette = state.palette;
        self.state.decks = state.decks.clone();
        self.deck_tempos.observe(&previous_decks, &self.state.decks);
        for (deck, previous) in previous_cues.iter().enumerate() {
            if self.state.decks[deck].current_cue != *previous {
                println!(
                    "Deck {} audible cue section: {:?}",
                    deck + 1,
                    self.state.decks[deck].current_cue
                );
            }
        }
        for (deck, previous) in previous_volumes.iter().enumerate() {
            if self.state.volumes[deck] != *previous {
                self.volumes.observe(deck, self.state.volumes[deck]);
            }
        }
        if self.state.master_bpm != previous_bpm {
            self.master_tempo.observe(self.state.master_bpm);
        }
        self.refresh_holds(Instant::now());
    }

    pub fn pad(&mut self, note: u8, pressed: bool) -> Result<Vec<OscMessage>, &'static str> {
        if !(36..=99).contains(&note) {
            return Ok(vec![]);
        }
        let index = usize::from(note - 36);
        let row = index / 8;
        let column = index % 8;
        let mask = 1 << column;
        let was_pressed = self.held[row] & mask != 0;
        if pressed == was_pressed {
            return Ok(vec![]);
        }
        if pressed {
            self.held[row] |= mask;
        } else {
            self.held[row] &= !mask;
        }
        let deck_number = 4 - row / 2;
        let deck_index = deck_number - 1;
        if row % 2 == 1 {
            let mut messages = Vec::new();
            if pressed && self.held[row] == mask {
                let deck = &self.state.decks[deck_index];
                if deck.loaded != Some(true)
                    || deck.playing.is_none()
                    || deck.play_pending != Some(false)
                {
                    self.held[row] &= !mask;
                    return Err("Cue requires loaded playback feedback and no pending start");
                }
                // Choose mode on first press only: overlapping preview pads must not latch playback.
                messages.push(command(deck_number, "CueSlip", 0));
                messages.push(command(
                    deck_number,
                    "CueMomentary",
                    i32::from(deck.playing == Some(false)),
                ));
            }
            messages.push(OscMessage {
                addr: format!("/AutoPilot/Deck/{deck_number}/HotCue"),
                args: vec![
                    OscType::Int(column as i32 + 1),
                    OscType::Int(i32::from(pressed)),
                ],
            });
            return Ok(messages);
        }
        if !pressed {
            return Ok(vec![]);
        }
        let deck = &self.state.decks[deck_index];
        if column == 0 {
            return Ok(vec![command(deck_number, "PlayPause", 1)]);
        }
        // Mode and loop actions require a loaded deck confirmed by feedback.
        if deck.loaded != Some(true) {
            return Err("Deck not loaded or feedback not synchronized");
        }
        if matches!(column, 4 | 5) {
            match (deck.playing, deck.play_pending) {
                (_, Some(true)) => {
                    return Err("Seeking is blocked while a start is pending");
                }
                (Some(_), Some(false)) => {
                    return Ok(vec![command(
                        deck_number,
                        if column == 4 {
                            "SkipBarBack"
                        } else {
                            "SkipBarForward"
                        },
                        1,
                    )]);
                }
                _ => return Err("Playback state unknown; enable Playing and PlayPending feedback"),
            }
        }
        let messages = match column {
            1 => {
                if deck.loop_active.is_none() {
                    return Err("Loop state unknown; enable Loop/LoopInfo feedback");
                }
                // The app owns loop state and uses its configured Default Loop length.
                vec![command(deck_number, "Loop", 1)]
            }
            2 | 3 => {
                if deck.loop_active != Some(true) {
                    return Err("Loop resize requires an active loop confirmed by feedback");
                }
                vec![command(
                    deck_number,
                    if column == 2 { "LoopIn" } else { "LoopOut" },
                    1,
                )]
            }
            6 => {
                for request in &mut self.state.intent {
                    request.master = false;
                }
                self.state.intent[deck_index].master = true;
                vec![command(deck_number, "TempoMaster", 1)]
            }
            7 => vec![command(deck_number, "TempoSync", 1)],
            _ => unreachable!(),
        };
        Ok(messages)
    }

    /// Release held hot cues without generating performance actions.
    pub fn release_all(&mut self) -> Vec<OscMessage> {
        (36..=99)
            .flat_map(|note| self.pad(note, false).unwrap_or_default())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn loaded() -> Controller {
        let mut controller = Controller::default();
        for deck in &mut controller.state.decks {
            deck.loaded = Some(true);
            deck.loop_active = Some(false);
            deck.playing = Some(true);
            deck.play_pending = Some(false);
        }
        controller
    }
    fn press(controller: &mut Controller, note: u8) -> Vec<OscMessage> {
        let messages = controller.pad(note, true).unwrap();
        assert!(controller.pad(note, false).unwrap().is_empty());
        messages
    }
    #[test]
    fn master_dial_uses_confirmed_bpm_and_does_not_take_clock_ownership() {
        let mut controller = Controller::new(None, 0.25, false, 0.005);
        assert!(controller.control(79, 1).is_err());
        controller.feedback(
            &OscPacket::Message(OscMessage {
                addr: "/Syndicate/Header/BPM".into(),
                args: vec![OscType::Float(120.0)],
            }),
            "/Syndicate",
        );
        let commands = controller.control(79, 2).unwrap();
        assert_eq!(
            commands,
            vec![OscMessage {
                addr: "/AutoPilot/Header/BPM".into(),
                args: vec![OscType::Float(120.5)]
            }]
        );
        assert_eq!(controller.state.master_bpm, Some(120.0));
        assert!(controller.control(79, 2).unwrap().is_empty());
        controller.cancel_pending_controls();
        assert!(controller.poll_controls(Instant::now()).unwrap().is_empty());
    }
    #[test]
    fn volume_encoders_require_feedback_and_preserve_confirmed_values() {
        let mut controller = Controller::default();
        assert!(controller.control(72, 1).is_err());
        controller.feedback(
            &OscPacket::Message(OscMessage {
                addr: "/Syndicate/Mixer/CH1/Volume".into(),
                args: vec![OscType::Float(0.5)],
            }),
            "/Syndicate",
        );
        let messages = controller.control(72, 1).unwrap();
        assert_eq!(messages[0].addr, "/AutoPilot/Mixer/CH1/Volume");
        assert_eq!(controller.state.volumes[0], Some(0.5));
        assert!(controller.control(71, 1).is_err());
        controller.control(72, 1).unwrap();
        controller.cancel_pending_controls();
        assert!(controller.poll_controls(Instant::now()).unwrap().is_empty());
    }
    #[test]
    fn deck_tempo_controls_use_confirmed_slider_without_changing_master_or_sync() {
        let mut controller = Controller::default();
        for (path, value) in [
            ("Loaded", OscType::Int(1)),
            ("TempoSliderEnabled", OscType::Int(1)),
            ("TempoSlider", OscType::Float(0.0)),
        ] {
            controller.feedback(
                &OscPacket::Message(OscMessage {
                    addr: format!("/Syndicate/Deck/1/{path}"),
                    args: vec![value],
                }),
                "/Syndicate",
            );
        }
        let messages = controller.control(71, 1).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].addr, "/AutoPilot/Deck/1/TempoSlider");
        assert_eq!(controller.state.decks[0].tempo_slider, Some(0.0));
        assert_eq!(controller.state.master_bpm, None);
        controller.control(71, 5).unwrap();
        controller.cancel_pending_controls();
        assert!(controller.poll_controls(Instant::now()).unwrap().is_empty());
    }
    #[test]
    fn all_cues_follow_top_to_bottom_decks() {
        let mut state = loaded();
        for deck in 1..=4 {
            for cue in 1..=8 {
                let note = 92 - (deck - 1) * 16 + cue - 1;
                let event = state.pad(note, true).unwrap();
                assert_eq!(event[2].addr, format!("/AutoPilot/Deck/{deck}/HotCue"));
                assert_eq!(
                    event[2].args,
                    vec![OscType::Int(cue.into()), OscType::Int(1)]
                );
                assert_eq!(state.pad(note, false).unwrap()[0].args[1], OscType::Int(0));
            }
        }
    }
    #[test]
    fn performance_rows_map_all_four_decks() {
        for (base, deck) in [(84, 1), (68, 2), (52, 3), (36, 4)] {
            let mut state = loaded();
            for (column, name) in [
                (0, "PlayPause"),
                (1, "Loop"),
                (4, "SkipBarBack"),
                (5, "SkipBarForward"),
                (6, "TempoMaster"),
                (7, "TempoSync"),
            ] {
                assert_eq!(
                    press(&mut state, base + column)[0].addr,
                    format!("/AutoPilot/Deck/{deck}/{name}")
                );
            }
            state.state.decks[deck - 1].loop_active = Some(true);
            assert_eq!(
                press(&mut state, base + 2),
                vec![command(deck, "LoopIn", 1)]
            );
            assert_eq!(
                press(&mut state, base + 3),
                vec![command(deck, "LoopOut", 1)]
            );
        }
    }
    #[test]
    fn loop_toggles_on_press_and_never_sets_manual_points() {
        let mut state = loaded();
        assert_eq!(state.pad(85, true).unwrap(), vec![command(1, "Loop", 1)]);
        assert!(state.pad(85, true).unwrap().is_empty());
        assert!(state.pad(85, false).unwrap().is_empty());
        state.state.decks[0].loop_active = Some(true);
        assert_eq!(press(&mut state, 85), vec![command(1, "Loop", 1)]);
        // Do not optimistically change app state when sending a toggle.
        assert_eq!(state.state.decks[0].loop_active, Some(true));
    }
    #[test]
    fn cue_mode_is_selected_before_press_and_release_never_toggles_playback() {
        for playing in [false, true] {
            let mut state = loaded();
            state.state.decks[0].playing = Some(playing);
            let messages = state.pad(92, true).unwrap();
            assert_eq!(messages.len(), 3);
            assert_eq!(messages[0], command(1, "CueSlip", 0));
            assert_eq!(messages[1], command(1, "CueMomentary", i32::from(!playing)));
            assert_eq!(messages[2].args, vec![OscType::Int(1), OscType::Int(1)]);
            assert!(state.pad(92, true).unwrap().is_empty());
            state.state.decks[0].playing = Some(true);
            assert_eq!(state.pad(93, true).unwrap().len(), 1);
            let release = state.pad(92, false).unwrap();
            assert_eq!(release.len(), 1);
            assert_eq!(release[0].args, vec![OscType::Int(1), OscType::Int(0)]);
            assert_eq!(state.release_all().len(), 1);
            assert_eq!(
                state.pad(94, true).unwrap()[1],
                command(1, "CueMomentary", 0)
            );
        }
    }
    #[test]
    fn cue_requires_confirmed_transport_but_releases_survive_feedback_loss() {
        let mut state = Controller::default();
        assert!(state.pad(92, true).is_err());
        assert!(state.release_all().is_empty());
        state.state = loaded().state;
        state.state.decks[0].play_pending = Some(true);
        assert!(state.pad(92, true).is_err());
        state.state.decks[0].play_pending = Some(false);
        assert_eq!(state.pad(92, true).unwrap().len(), 3);
        state.state = State::default();
        assert_eq!(state.release_all().len(), 1);
    }
    #[test]
    fn resize_and_modes_are_guarded() {
        let mut state = Controller::default();
        assert!(state.pad(86, true).is_err());
        state.pad(86, false).unwrap();
        state.state.decks[0].loaded = Some(true);
        assert!(state.pad(86, true).is_err());
        assert!(state.pad(85, true).is_err());
    }
    #[test]
    fn debounce_and_shutdown_never_toggle_modes() {
        let mut state = loaded();
        assert_eq!(
            state.pad(89, true).unwrap(),
            vec![command(1, "SkipBarForward", 1)]
        );
        assert!(state.pad(89, true).unwrap().is_empty());
        state.pad(92, true).unwrap();
        let cleanup = state.release_all();
        assert_eq!(cleanup.len(), 1);
        assert!(cleanup[0].addr.ends_with("/HotCue"));
        assert_eq!(cleanup[0].args, vec![OscType::Int(1), OscType::Int(0)]);
        assert!(state.release_all().is_empty());
    }
    #[test]
    fn feedback_tracks_loop_activation_and_unload() {
        let mut state = loaded();
        state.feedback(&OscPacket::Message(command(1, "Loop", 1)), "/AutoPilot");
        assert_eq!(state.state.decks[0].loop_active, Some(true));
        state.feedback(&OscPacket::Message(command(1, "Loaded", 0)), "/AutoPilot");
        assert_eq!(state.state.decks[0].loop_active, None);
        assert!(state.pad(85, true).is_err());
    }
    #[test]
    fn keys_seek_one_bar_paused_or_playing_on_all_decks_without_changing_modes() {
        for playing in [false, true] {
            let mut state = loaded();
            for (index, base) in [84, 68, 52, 36].into_iter().enumerate() {
                state.state.decks[index].playing = Some(playing);
                assert_eq!(
                    press(&mut state, base + 4),
                    vec![command(index + 1, "SkipBarBack", 1)]
                );
                assert_eq!(
                    press(&mut state, base + 5),
                    vec![command(index + 1, "SkipBarForward", 1)]
                );
                assert_eq!(state.state.decks[index].playing, Some(playing));
            }
        }
    }
    #[test]
    fn seek_requires_confirmed_playback_state_and_no_pending_start() {
        for (playing, pending) in [
            (None, None),
            (Some(false), None),
            (Some(false), Some(true)),
            (Some(true), Some(true)),
            (None, Some(false)),
            (Some(true), None),
        ] {
            let mut state = loaded();
            state.state.decks[0].playing = playing;
            state.state.decks[0].play_pending = pending;
            assert!(state.pad(88, true).is_err());
            assert!(state.pad(89, true).is_err());
        }
    }
    #[test]
    fn seek_is_debounced_and_release_does_not_switch_mode() {
        let mut state = loaded();
        state.state.decks[0].playing = Some(false);
        assert_eq!(
            state.pad(88, true).unwrap(),
            vec![command(1, "SkipBarBack", 1)]
        );
        assert!(state.pad(88, true).unwrap().is_empty());
        state.state.decks[0].playing = Some(true);
        assert!(state.pad(88, false).unwrap().is_empty());
        assert_eq!(
            state.pad(88, true).unwrap(),
            vec![command(1, "SkipBarBack", 1)]
        );
    }
}
