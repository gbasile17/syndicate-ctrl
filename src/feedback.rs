use rosc::{OscMessage, OscPacket, OscType};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deck {
    pub loaded: Option<bool>,
    pub playing: Option<bool>,
    pub play_pending: Option<bool>,
    pub cue_pressed: [bool; 8],
    /// Audible cue section from CuePass, not the last pad pressed.
    pub current_cue: Option<u8>,
    pub title: String,
    pub artist: String,
    pub key: String,
    pub bpm: Option<f32>,
    pub progress: Option<f32>,
    pub duration: Option<f32>,
    pub cues: Option<[u8; 8]>,
    pub loop_active: Option<bool>,
    pub loop_start: Option<f32>,
    pub loop_end: Option<f32>,
    pub synced: Option<bool>,
    pub tempo_slider: Option<f32>,
    pub tempo_slider_enabled: Option<bool>,
}

/// Requests are local intent, not confirmation from the application.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Intent {
    pub master: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub master_bpm: Option<f32>,
    /// Mixer values persist across track unloads.
    pub volumes: [Option<f32>; 4],
    pub eject_enabled: bool,
    pub eject_hold: [Option<crate::screen_buttons::HoldStage>; 4],
    /// Last pane requested by the controller; the app does not publish browser focus.
    pub browser_pane: Option<crate::browser::Pane>,
    pub palette: [Option<[u8; 3]>; 8],
    pub decks: [Deck; 4],
    pub intent: [Intent; 4],
}

impl State {
    pub fn apply_packet(&mut self, packet: &OscPacket, root: &str) {
        match packet {
            OscPacket::Message(message) => {
                if let Some(suffix) = message.addr.strip_prefix(root)
                    && suffix.starts_with('/')
                {
                    let normalized = OscMessage {
                        addr: format!("/AutoPilot{suffix}"),
                        args: message.args.clone(),
                    };
                    self.apply(&normalized);
                }
            }
            OscPacket::Bundle(bundle) => {
                for packet in &bundle.content {
                    self.apply_packet(packet, root);
                }
            }
        }
    }
    pub fn apply(&mut self, message: &OscMessage) {
        let args = &message.args;
        if message.addr == "/AutoPilot/Header/BPM" {
            if let [OscType::Float(bpm)] = args.as_slice()
                && bpm.is_finite()
                && (20.0..=999.0).contains(bpm)
            {
                self.master_bpm = Some(*bpm);
            }
            return;
        }
        if let Some(path) = message.addr.strip_prefix("/AutoPilot/Mixer/CH") {
            if let Some((number, "Volume")) = path.split_once('/')
                && let Ok(number @ 1..=4) = number.parse::<usize>()
                && let [OscType::Float(value)] = args.as_slice()
                && value.is_finite()
                && (0.0..=1.0).contains(value)
            {
                self.volumes[number - 1] = Some(*value);
            }
            return;
        }
        if message.addr == "/AutoPilot/ColorPalette" {
            let parse = |values: &[OscType]| {
                if let [
                    OscType::Int(slot @ 1..=8),
                    OscType::Int(r @ 0..=255),
                    OscType::Int(g @ 0..=255),
                    OscType::Int(b @ 0..=255),
                ] = values
                {
                    Some((*slot as usize - 1, [*r as u8, *g as u8, *b as u8]))
                } else {
                    None
                }
            };
            if let Some((slot, rgb)) = parse(args) {
                self.palette[slot] = Some(rgb);
            } else if args.len() == 8 {
                // Syndicate sends all eight colors as OSC arrays in one message.
                let mut palette = [None; 8];
                for value in args {
                    let OscType::Array(array) = value else {
                        return;
                    };
                    let Some((slot, rgb)) = parse(&array.content) else {
                        return;
                    };
                    if palette[slot].is_some() {
                        return;
                    }
                    palette[slot] = Some(rgb);
                }
                self.palette = palette;
            }
            return;
        }
        let Some(path) = message.addr.strip_prefix("/AutoPilot/Deck/") else {
            return;
        };
        let Some((number, field)) = path.split_once('/') else {
            return;
        };
        let Ok(number @ 1..=4) = number.parse::<usize>() else {
            return;
        };
        let deck = &mut self.decks[number - 1];
        match (field, args.as_slice()) {
            ("Loaded", [OscType::Int(value @ 0..=1)]) => {
                // Unload invalidates old metadata. A Loaded=1 resend can arrive after metadata.
                if *value == 0 {
                    *deck = Deck::default();
                }
                deck.loaded = Some(*value == 1);
            }
            ("Loop", [OscType::Int(value @ 0..=1)]) => deck.loop_active = Some(*value == 1),
            ("LoopStart", [OscType::Float(value)]) if value.is_finite() => {
                deck.loop_start = Some(*value)
            }
            ("LoopEnd", [OscType::Float(value)]) if value.is_finite() => {
                deck.loop_end = Some(*value)
            }
            (
                "LoopInfo",
                [
                    OscType::Int(active @ 0..=1),
                    OscType::Float(start),
                    OscType::Float(end),
                ],
            ) if start.is_finite() && end.is_finite() => {
                deck.loop_active = Some(*active == 1);
                deck.loop_start = Some(*start);
                deck.loop_end = Some(*end);
            }
            ("Sync", [OscType::Int(value @ 0..=1)]) => deck.synced = Some(*value == 1),
            ("TempoSliderEnabled", [OscType::Int(value @ 0..=1)]) => {
                deck.tempo_slider_enabled = Some(*value == 1)
            }
            ("TempoSlider", [OscType::Float(value)])
                if value.is_finite() && (-1.0..=1.0).contains(value) =>
            {
                deck.tempo_slider = Some(*value)
            }
            ("Playing", [OscType::Int(value @ 0..=1)]) => deck.playing = Some(*value == 1),
            ("PlayPending", [OscType::Int(value @ 0..=1)]) => deck.play_pending = Some(*value == 1),
            (
                "CuePass",
                [
                    OscType::String(_),
                    OscType::Int(cue @ 0..=8),
                    OscType::Int(0..=8),
                ],
            ) => {
                deck.current_cue = (*cue != 0).then_some(*cue as u8);
            }
            ("CuePress", [OscType::Int(cue @ 1..=8), OscType::Int(value @ 0..=1)]) => {
                deck.cue_pressed[*cue as usize - 1] = *value == 1;
            }
            ("BPM", [OscType::Float(value)]) if value.is_finite() && *value > 0.0 => {
                deck.bpm = Some(*value)
            }
            ("Progress", [OscType::Float(value)])
                if value.is_finite() && (0.0..=1.0).contains(value) =>
            {
                deck.progress = Some(*value)
            }
            (
                "TrackInfo",
                [
                    OscType::String(title),
                    OscType::String(artist),
                    OscType::String(key),
                    OscType::Float(bpm),
                    OscType::Float(duration),
                    OscType::Int(_),
                    OscType::Int(_),
                    OscType::String(_),
                ],
            ) => {
                let title: String = title.chars().take(256).collect();
                let artist: String = artist.chars().take(256).collect();
                let changed_track = deck.title != title || deck.artist != artist;
                if changed_track {
                    deck.current_cue = None;
                    deck.cue_pressed = [false; 8];
                    deck.progress = None;
                }
                deck.duration = (duration.is_finite() && *duration > 0.0).then_some(*duration);
                deck.title = title;
                deck.artist = artist;
                deck.key = key.chars().take(32).collect();
                // TrackInfo carries native BPM; do not overwrite current playback BPM on resend.
                if (changed_track || deck.bpm.is_none()) && bpm.is_finite() && *bpm > 0.0 {
                    deck.bpm = Some(*bpm);
                }
            }
            ("Cues", values) if values.len() == 16 => {
                let mut cues = [0; 8];
                for (index, pair) in values.as_chunks::<2>().0.iter().enumerate() {
                    let [OscType::Int(color @ 0..=8), OscType::String(_)] = pair else {
                        return;
                    };
                    cues[index] = *color as u8;
                }
                for (index, color) in cues.iter().enumerate() {
                    if *color == 0 {
                        deck.cue_pressed[index] = false;
                    }
                }
                if deck
                    .current_cue
                    .is_some_and(|cue| cues[usize::from(cue - 1)] == 0)
                {
                    deck.current_cue = None;
                }
                deck.cues = Some(cues);
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn message(path: &str, args: Vec<OscType>) -> OscMessage {
        OscMessage {
            addr: format!("/AutoPilot/{path}"),
            args,
        }
    }
    #[test]
    fn palette_validates_slot_and_rgb() {
        let mut state = State::default();
        state.apply(&message(
            "ColorPalette",
            vec![
                OscType::Int(8),
                OscType::Int(255),
                OscType::Int(128),
                OscType::Int(0),
            ],
        ));
        assert_eq!(state.palette[7], Some([255, 128, 0]));
        for slot in [0, 9] {
            state.apply(&message(
                "ColorPalette",
                vec![
                    OscType::Int(slot),
                    OscType::Int(0),
                    OscType::Int(0),
                    OscType::Int(0),
                ],
            ));
        }
        assert_eq!(state.palette.iter().flatten().count(), 1);
    }
    #[test]
    fn cues_update_atomically_and_unload_clears() {
        let mut state = State::default();
        let mut args: Vec<_> = (1..=8)
            .flat_map(|i| [OscType::Int(i), OscType::String(String::new())])
            .collect();
        state.apply(&message("Deck/1/Cues", args.clone()));
        assert_eq!(state.decks[0].cues, Some([1, 2, 3, 4, 5, 6, 7, 8]));
        args[14] = OscType::Int(9);
        state.apply(&message("Deck/1/Cues", args));
        assert_eq!(state.decks[0].cues, Some([1, 2, 3, 4, 5, 6, 7, 8]));
        state.apply(&message("Deck/1/Loaded", vec![OscType::Int(0)]));
        assert_eq!(state.decks[0].cues, None);
    }
    #[test]
    fn metadata_survives_loaded_resend_and_bundle_decodes() {
        let mut state = State::default();
        let info = message(
            "Deck/2/TrackInfo",
            vec![
                OscType::String("Track".into()),
                OscType::String("Artist".into()),
                OscType::String("Am".into()),
                OscType::Float(123.0),
                OscType::Float(180.0),
                OscType::Int(90),
                OscType::Int(360),
                OscType::String("track".into()),
            ],
        );
        let packet = OscPacket::Bundle(rosc::OscBundle {
            timetag: (0, 1).into(),
            content: vec![
                OscPacket::Message(info),
                OscPacket::Message(message("Deck/2/Loaded", vec![OscType::Int(1)])),
            ],
        });
        let wire = rosc::encoder::encode(&packet).unwrap();
        let (_, decoded) = rosc::decoder::decode_udp(&wire).unwrap();
        state.apply_packet(&decoded, "/AutoPilot");
        assert_eq!(state.decks[1].title, "Track");
        assert_eq!(state.decks[1].bpm, Some(123.0));
        assert_eq!(state.decks[1].loaded, Some(true));
    }
    #[test]
    fn syndicate_array_palette_and_root_boundary() {
        let mut state = State::default();
        let packet = OscPacket::Message(OscMessage {
            addr: "/Syndicate/ColorPalette".into(),
            args: (1..=8)
                .map(|slot| {
                    OscType::Array(rosc::OscArray {
                        content: vec![
                            OscType::Int(slot),
                            OscType::Int(0),
                            OscType::Int(245),
                            OscType::Int(255),
                        ],
                    })
                })
                .collect(),
        });
        let wire = rosc::encoder::encode(&packet).unwrap();
        let (_, decoded) = rosc::decoder::decode_udp(&wire).unwrap();
        state.apply_packet(&decoded, "/Synd");
        assert_eq!(state, State::default());
        state.apply_packet(&decoded, "/Syndicate");
        assert_eq!(state.palette, [Some([0, 245, 255]); 8]);
        let OscPacket::Message(mut malformed) = decoded else {
            panic!()
        };
        malformed.args[7] = malformed.args[0].clone();
        malformed.addr = "/AutoPilot/ColorPalette".into();
        state.apply(&malformed);
        assert_eq!(state.palette, [Some([0, 245, 255]); 8]);
    }
    #[test]
    fn cue_press_pending_and_unload_follow_feedback() {
        let mut state = State::default();
        state.apply(&message(
            "Deck/1/CuePress",
            vec![OscType::Int(8), OscType::Int(1)],
        ));
        state.apply(&message("Deck/1/PlayPending", vec![OscType::Int(1)]));
        assert!(state.decks[0].cue_pressed[7]);
        assert_eq!(state.decks[0].play_pending, Some(true));
        state.apply(&message(
            "Deck/1/CuePress",
            vec![OscType::Int(9), OscType::Int(1)],
        ));
        state.apply(&message(
            "Deck/1/CuePress",
            vec![OscType::Int(8), OscType::Int(0)],
        ));
        assert!(!state.decks[0].cue_pressed[7]);
        state.apply(&message(
            "Deck/1/CuePress",
            vec![OscType::Int(1), OscType::Int(1)],
        ));
        state.apply(&message("Deck/1/Loaded", vec![OscType::Int(0)]));
        assert_eq!(state.decks[0].cue_pressed, [false; 8]);
        assert_eq!(state.decks[0].play_pending, None);
    }
    #[test]
    fn loop_info_is_atomic_and_sync_is_boolean() {
        let mut state = State::default();
        state.apply(&message(
            "Deck/1/LoopInfo",
            vec![OscType::Int(1), OscType::Float(4.0), OscType::Float(8.0)],
        ));
        assert_eq!(state.decks[0].loop_active, Some(true));
        assert_eq!(state.decks[0].loop_start, Some(4.0));
        assert_eq!(state.decks[0].loop_end, Some(8.0));
        state.apply(&message(
            "Deck/1/LoopInfo",
            vec![
                OscType::Int(0),
                OscType::Float(f32::NAN),
                OscType::Float(2.0),
            ],
        ));
        assert_eq!(state.decks[0].loop_active, Some(true));
        state.apply(&message("Deck/1/Sync", vec![OscType::Int(1)]));
        assert_eq!(state.decks[0].synced, Some(true));
        state.apply(&message("Deck/1/Sync", vec![OscType::Int(2)]));
        assert_eq!(state.decks[0].synced, Some(true));
    }
    #[test]
    fn master_bpm_feedback_is_bounded_and_finite() {
        let mut state = State::default();
        state.apply(&message("Header/BPM", vec![OscType::Float(127.7)]));
        assert_eq!(state.master_bpm, Some(127.7));
        for value in [f32::NAN, f32::INFINITY, 19.0, 1000.0] {
            state.apply(&message("Header/BPM", vec![OscType::Float(value)]));
            assert_eq!(state.master_bpm, Some(127.7));
        }
    }
    #[test]
    fn volume_feedback_is_bounded_and_survives_track_unload() {
        let mut state = State::default();
        for deck in 1..=4 {
            state.apply(&message(
                &format!("Mixer/CH{deck}/Volume"),
                vec![OscType::Float(0.75)],
            ));
        }
        assert_eq!(state.volumes, [Some(0.75); 4]);
        for value in [f32::NAN, -0.1, 1.1] {
            state.apply(&message("Mixer/CH1/Volume", vec![OscType::Float(value)]));
        }
        state.apply(&message("Mixer/CH5/Volume", vec![OscType::Float(0.2)]));
        state.apply(&message("Deck/1/Loaded", vec![OscType::Int(0)]));
        assert_eq!(state.volumes, [Some(0.75); 4]);
    }
    #[test]
    fn cue_pass_tracks_the_audible_section_and_zero_clears_it() {
        let mut state = State::default();
        state.apply(&message(
            "Deck/1/CuePass",
            vec![
                OscType::String("Intro".into()),
                OscType::Int(3),
                OscType::Int(2),
            ],
        ));
        assert_eq!(state.decks[0].current_cue, Some(3));
        state.apply(&message(
            "Deck/1/CuePress",
            vec![OscType::Int(7), OscType::Int(1)],
        ));
        assert_eq!(state.decks[0].current_cue, Some(3));
        state.apply(&message(
            "Deck/1/CuePass",
            vec![
                OscType::String("Invalid".into()),
                OscType::Int(9),
                OscType::Int(2),
            ],
        ));
        assert_eq!(state.decks[0].current_cue, Some(3));
        state.apply(&message(
            "Deck/1/CuePass",
            vec![
                OscType::String(String::new()),
                OscType::Int(0),
                OscType::Int(0),
            ],
        ));
        assert_eq!(state.decks[0].current_cue, None);
        state.apply(&message(
            "Deck/1/CuePass",
            vec![
                OscType::String("Outro".into()),
                OscType::Int(8),
                OscType::Int(8),
            ],
        ));
        state.apply(&message("Deck/1/Loaded", vec![OscType::Int(0)]));
        assert_eq!(state.decks[0].current_cue, None);
    }
    #[test]
    fn tempo_slider_feedback_is_bounded_and_cleared_on_unload() {
        let mut state = State::default();
        state.apply(&message("Deck/2/TempoSlider", vec![OscType::Float(-0.25)]));
        state.apply(&message("Deck/2/TempoSliderEnabled", vec![OscType::Int(1)]));
        for value in [f32::NAN, -1.1, 1.1] {
            state.apply(&message("Deck/2/TempoSlider", vec![OscType::Float(value)]));
        }
        assert_eq!(state.decks[1].tempo_slider, Some(-0.25));
        assert_eq!(state.decks[1].tempo_slider_enabled, Some(true));
        state.apply(&message("Deck/2/Loaded", vec![OscType::Int(0)]));
        assert_eq!(state.decks[1].tempo_slider, None);
        assert_eq!(state.decks[1].tempo_slider_enabled, None);
    }
    #[test]
    fn track_info_resend_preserves_current_playback_bpm() {
        let mut state = State::default();
        let info = message(
            "Deck/1/TrackInfo",
            vec![
                OscType::String("Track".into()),
                OscType::String("Artist".into()),
                OscType::String("Am".into()),
                OscType::Float(120.0),
                OscType::Float(180.0),
                OscType::Int(90),
                OscType::Int(360),
                OscType::String("track".into()),
            ],
        );
        state.apply(&info);
        state.apply(&message("Deck/1/BPM", vec![OscType::Float(125.0)]));
        state.apply(&info);
        assert_eq!(state.decks[0].bpm, Some(125.0));
    }
    #[test]
    fn duration_is_validated_and_track_replacement_invalidates_seek_position() {
        let mut state = State::default();
        let info = |title: &str, duration: f32| {
            message(
                "Deck/1/TrackInfo",
                vec![
                    OscType::String(title.into()),
                    OscType::String("Artist".into()),
                    OscType::String("Am".into()),
                    OscType::Float(120.0),
                    OscType::Float(duration),
                    OscType::Int(10),
                    OscType::Int(40),
                    OscType::String("track".into()),
                ],
            )
        };
        state.apply(&info("A", 100.0));
        assert_eq!(state.decks[0].duration, Some(100.0));
        state.apply(&message("Deck/1/Progress", vec![OscType::Float(0.5)]));
        state.apply(&info("A", 100.0));
        assert_eq!(state.decks[0].progress, Some(0.5));
        state.apply(&info("B", 200.0));
        assert_eq!(state.decks[0].progress, None);
        for duration in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            state.apply(&info("B", duration));
            assert_eq!(state.decks[0].duration, None);
        }
        state.apply(&info("B", 200.0));
        state.apply(&message("Deck/1/Loaded", vec![OscType::Int(0)]));
        assert_eq!(state.decks[0].duration, None);
    }
    #[test]
    fn malformed_fields_are_ignored() {
        let mut state = State::default();
        for path in ["Deck/0/BPM", "Deck/5/BPM", "Deck/1/BPM"] {
            state.apply(&message(path, vec![OscType::Float(f32::NAN)]));
        }
        state.apply(&message("Deck/1/Progress", vec![OscType::Float(2.0)]));
        assert_eq!(state, State::default());
    }
}
