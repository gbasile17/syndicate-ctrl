//! Push adapter: existing control semantics behind the shared module lifecycle.
use super::{
    Context, Driver, Registration, Reset,
    action::{Action, DeckId, LocalAction},
    profile::{InputProfile, PortMatch},
};
use crate::{
    config::Config,
    controller::Controller,
    feedback::State,
    midi::{self, Event},
};

pub fn decode(bytes: &[u8]) -> Option<[u8; 3]> {
    if bytes == [0xfe] {
        return Some([0xfe, 0, 0]);
    }
    if bytes.len() == 3
        && ((matches!(bytes[0], 0x80 | 0x90) && (36..=99).contains(&bytes[1]) && bytes[2] <= 127)
            || matches!(bytes, [0xb0, 3 | 9 | 14 | 20..=27 | 71..=79, 0..=127]))
    {
        Some([bytes[0], bytes[1], bytes[2]])
    } else {
        None
    }
}
struct Settings {
    addresses: Option<[String; 4]>,
    bpm_step: f32,
    eject_midi: bool,
    volume_step: f32,
}
impl Settings {
    fn controller(&self) -> Controller {
        Controller::new(
            self.addresses.clone(),
            self.bpm_step,
            self.eject_midi,
            self.volume_step,
        )
    }
}
struct Push {
    controller: Controller,
    settings: Settings,
}
impl Push {
    fn actions(&mut self, messages: Vec<rosc::OscMessage>) -> Vec<Action> {
        let mut actions: Vec<_> = messages.into_iter().map(Action::from_message).collect();
        actions.extend(
            self.controller
                .take_midi_ejects()
                .into_iter()
                .filter_map(|deck| DeckId::new(deck + 1))
                .map(|deck| Action::Local(LocalAction::MidiEject { deck })),
        );
        actions
    }
}
impl Driver for Push {
    fn observe(&mut self, ctx: &Context<'_>) {
        self.controller.observe(ctx.state);
        self.controller.refresh_holds(ctx.now);
    }
    fn snapshot(&self, _: &Context<'_>) -> State {
        self.controller.state.clone()
    }
    fn input(&mut self, bytes: [u8; 3], ctx: &Context<'_>) -> Vec<Action> {
        if !ctx.ready {
            return vec![];
        }
        let result = match midi::decode(&bytes) {
            Event::Pad { note, pressed, .. } => self.controller.pad(note, pressed),
            Event::Control { cc, value } => self.controller.control(cc, value),
            _ => return vec![],
        };
        match result {
            Ok(messages) => self.actions(messages),
            Err(reason) => {
                eprintln!("Ignored Push input {bytes:?}: {reason}");
                vec![]
            }
        }
    }
    fn poll(&mut self, ctx: &Context<'_>) -> Vec<Action> {
        self.controller.refresh_holds(ctx.now);
        if !ctx.ready {
            return vec![];
        }
        match self.controller.poll_controls(ctx.now) {
            Ok(messages) => self.actions(messages),
            Err(reason) => {
                eprintln!("Push control update: {reason}");
                vec![]
            }
        }
    }
    fn reset(&mut self, _: Reset) -> Vec<Action> {
        let releases = self.controller.release_all();
        self.controller.cancel_pending_controls();
        self.controller = self.settings.controller();
        releases.into_iter().map(Action::from_message).collect()
    }
    fn detail(&self) -> String {
        "Four-deck Push mapping".into()
    }
}
pub fn register(
    config: &Config,
    input_port: &str,
    presentation_port: Option<&str>,
) -> Registration {
    let settings = Settings {
        addresses: config.eject_addresses.clone(),
        bpm_step: config.master_bpm_step,
        eject_midi: config.eject_midi,
        volume_step: config.volume_step,
    };
    Registration {
        key: "midi".into(),
        label: "Push MIDI".into(),
        input: InputProfile {
            ports: PortMatch::Exact(input_port.into()),
            decode,
            bind_first: false,
        },
        input_id: None,
        output: None,
        output_id: None,
        driver: Box::new(Push {
            controller: settings.controller(),
            settings,
        }),
        service: Some(Box::new(super::push_service::PushService::new(
            presentation_port.map(str::to_owned),
            config.eject_midi && config.eject_addresses.is_none(),
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Box<dyn Driver>, State) {
        let config: Config = toml::from_str(include_str!("../../config/default.toml")).unwrap();
        let mut state = State::default();
        for deck in &mut state.decks {
            deck.loaded = Some(true);
            deck.playing = Some(false);
            deck.play_pending = Some(false);
        }
        state.master_bpm = Some(120.0);
        state.volumes = [Some(0.5); 4];
        (register(&config, "Test", None).driver, state)
    }
    fn context(state: &State) -> Context<'_> {
        Context {
            state,
            ready: true,
            now: std::time::Instant::now(),
            flash: true,
        }
    }
    #[test]
    fn adapter_preserves_pad_and_encoder_messages_and_presentation_state() {
        let config: Config = toml::from_str(include_str!("../../config/default.toml")).unwrap();
        for playing in [false, true] {
            for note in 36..=99 {
                let (mut push, mut state) = fixture();
                state.decks.iter_mut().for_each(|d| {
                    d.playing = Some(playing);
                    d.loop_active = Some(true);
                });
                let ctx = context(&state);
                push.observe(&ctx);
                let mut original = Controller::new(
                    config.eject_addresses.clone(),
                    config.master_bpm_step,
                    config.eject_midi,
                    config.volume_step,
                );
                original.observe(&state);
                for pressed in [true, true, false] {
                    let expected = original.pad(note, pressed).unwrap_or_default();
                    let actual: Vec<_> = push
                        .input(
                            [
                                if pressed { 0x90 } else { 0x80 },
                                note,
                                if pressed { 127 } else { 0 },
                            ],
                            &ctx,
                        )
                        .into_iter()
                        .filter_map(Action::message)
                        .collect();
                    assert_eq!(
                        actual, expected,
                        "note {note}, pressed {pressed}, playing {playing}"
                    );
                    assert_eq!(push.snapshot(&ctx), original.state);
                }
            }
        }
        for cc in [
            3, 9, 14, 20, 21, 22, 23, 24, 25, 26, 27, 71, 72, 73, 74, 75, 76, 77, 78, 79,
        ] {
            let (mut push, mut state) = fixture();
            for deck in &mut state.decks {
                deck.tempo_slider = Some(0.0);
                deck.tempo_slider_enabled = Some(true);
            }
            let ctx = context(&state);
            push.observe(&ctx);
            let mut original = Controller::new(
                config.eject_addresses.clone(),
                config.master_bpm_step,
                config.eject_midi,
                config.volume_step,
            );
            original.observe(&state);
            for value in [1, 0] {
                let expected = original.control(cc, value).unwrap_or_default();
                let actual: Vec<_> = push
                    .input([0xb0, cc, value], &ctx)
                    .into_iter()
                    .filter_map(Action::message)
                    .collect();
                assert_eq!(actual, expected, "CC {cc}");
                assert_eq!(push.snapshot(&ctx), original.state);
            }
        }
    }
    #[test]
    fn authoritative_updates_preserve_browser_and_intent_but_reset_clears_them() {
        let (mut push, state) = fixture();
        let ctx = context(&state);
        push.observe(&ctx);
        push.input([0xb0, 9, 127], &ctx);
        push.input([0x90, 90, 127], &ctx);
        push.observe(&ctx);
        assert_eq!(
            push.snapshot(&ctx).browser_pane,
            Some(crate::browser::Pane::Tracks)
        );
        assert!(push.snapshot(&ctx).intent[0].master);
        push.reset(Reset::InputChanged);
        assert!(push.snapshot(&ctx).browser_pane.is_none());
        assert!(!push.snapshot(&ctx).intent[0].master);
    }
    #[test]
    fn cue_release_and_pending_encoder_cleanup_match_existing_mapping() {
        let (mut push, state) = fixture();
        let ctx = context(&state);
        push.observe(&ctx);
        let press = push.input([0x90, 92, 127], &ctx);
        assert_eq!(press.len(), 3);
        push.input([0xb0, 79, 1], &ctx);
        push.input([0xb0, 79, 20], &ctx);
        let releases = push.reset(Reset::ApplicationChanged);
        assert_eq!(releases.len(), 1);
        assert!(releases[0].release());
        assert!(push.reset(Reset::Shutdown).is_empty());
        push.observe(&ctx);
        assert!(push.poll(&ctx).is_empty());
    }
    #[test]
    fn local_eject_requests_are_not_osc_and_reset_does_not_fire_them() {
        let (mut push, state) = fixture();
        let ctx = context(&state);
        push.observe(&ctx);
        assert!(push.input([0xb0, 21, 127], &ctx).is_empty());
        assert!(push.reset(Reset::ApplicationChanged).is_empty());
        push.observe(&ctx);
        assert!(push.input([0xb0, 21, 0], &ctx).is_empty());
        assert!(
            Action::Local(LocalAction::MidiEject {
                deck: DeckId::new(1).unwrap()
            })
            .message()
            .is_none()
        );
    }
}
