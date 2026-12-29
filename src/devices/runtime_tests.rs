use super::*;
use midir::MidiOutput;
struct DeliberatelyUnsafe {
    held: bool,
}
impl Driver for DeliberatelyUnsafe {
    fn input(&mut self, _: [u8; 3], _: &Context<'_>) -> Vec<Action> {
        self.held = true;
        vec![Action::Trigger(
            super::super::action::DeckId::new(1).unwrap(),
            super::super::action::Trigger::PlayPause,
        )]
    }
    fn reset(&mut self, _: Reset) -> Vec<Action> {
        let deck = super::super::action::DeckId::new(1).unwrap();
        let mut result = vec![Action::Trigger(
            deck,
            super::super::action::Trigger::PlayPause,
        )];
        if std::mem::take(&mut self.held) {
            result.push(Action::Hold(deck, super::super::action::Hold::Cue, false));
        }
        result
    }
    fn detail(&self) -> String {
        "test".into()
    }
}
#[test]
fn shared_runtime_blocks_offline_actions_and_non_release_cleanup() {
    let state = State::default();
    let now = Instant::now();
    let mut ctx = Context {
        state: &state,
        ready: false,
        now,
        flash: true,
    };
    let mut mapping = Mapping {
        driver: Box::new(DeliberatelyUnsafe { held: false }),
        was_ready: false,
        epoch: 0,
        generation: 0,
    };
    assert!(
        mapping
            .process(vec![[0x90, 1, 127]], &ctx, 0, 0, true)
            .is_empty()
    );
    ctx.ready = true;
    assert!(
        mapping
            .process(vec![[0x90, 1, 127]], &ctx, 0, 0, true)
            .is_empty()
    );
    assert_eq!(
        mapping
            .process(vec![[0x90, 1, 127]], &ctx, 0, 0, true)
            .len(),
        1
    );
    let releases = mapping.process(vec![], &ctx, 0, 1, false);
    assert_eq!(releases.len(), 1);
    assert!(releases[0].release());
    assert!(mapping.reset(Reset::Shutdown).is_empty());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires CoreMIDI; verifies Push and another module share recovery without coupling"]
fn push_module_disconnect_does_not_reset_other_controllers() {
    use midir::os::unix::VirtualOutput;
    let push_name = format!("synctl Push module test {}", std::process::id());
    let other_name = format!("synctl other module test {}", std::process::id());
    let mut push_source = MidiOutput::new("synctl Push module test")
        .unwrap()
        .create_virtual(&push_name)
        .unwrap();
    let mut other_source = MidiOutput::new("synctl other module test")
        .unwrap()
        .create_virtual(&other_name)
        .unwrap();
    let mut config: Config = toml::from_str(include_str!("../../config/default.toml")).unwrap();
    config.eject_midi = false;
    config.controllers.push(crate::config::ControllerConfig {
        driver: "simple-midi".into(),
        input_name: Some(other_name),
        input_id: None,
        output_id: None,
        initial_deck: 2,
        options: Default::default(),
    });
    let mut manager = Manager::for_bridge(
        &config,
        &push_name,
        None,
        Status::new(&config, false),
        false,
    )
    .unwrap();
    let mut state = State::default();
    for deck in &mut state.decks {
        deck.loaded = Some(true);
        deck.playing = Some(false);
        deck.play_pending = Some(false);
    }
    let pump = |manager: &mut Manager, duration: Duration| {
        let start = Instant::now();
        let mut commands = vec![];
        while start.elapsed() < duration {
            commands.extend(manager.poll(&state, true, 0, Instant::now(), &[]));
            std::thread::sleep(Duration::from_millis(10));
        }
        commands
    };
    assert!(pump(&mut manager, Duration::from_millis(150)).is_empty());
    push_source.send(&[0x90, 92, 127]).unwrap();
    other_source.send(&[0x90, 61, 127]).unwrap();
    let commands = pump(&mut manager, Duration::from_millis(100));
    assert_eq!(commands.len(), 4);
    drop(push_source);
    std::thread::sleep(Duration::from_millis(1100));
    let releases = pump(&mut manager, Duration::from_millis(100));
    assert_eq!(releases.len(), 1);
    assert!(releases[0].addr.ends_with("/Deck/1/HotCue"));
    assert!(!manager.slots[0].input.is_connected());
    assert!(manager.slots[1].input.is_connected());
    other_source.send(&[0x80, 61, 0]).unwrap();
    let commands = pump(&mut manager, Duration::from_millis(100));
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].addr, "/AutoPilot/Deck/2/Cue");
    assert_eq!(commands[0].args, vec![rosc::OscType::Int(0)]);
    assert!(manager.reset().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires CoreMIDI; tests an optional module through the shared runtime"]
fn example_module_uses_shared_discovery_and_disconnect_cleanup() {
    use midir::os::unix::VirtualOutput;
    let name = format!("synctl example controller {}", std::process::id());
    let mut source = MidiOutput::new("synctl example source")
        .unwrap()
        .create_virtual(&name)
        .unwrap();
    let mut config: Config = toml::from_str(include_str!("../../config/default.toml")).unwrap();
    config.controllers.push(crate::config::ControllerConfig {
        driver: "simple-midi".into(),
        input_name: Some(name),
        input_id: None,
        output_id: None,
        initial_deck: 4,
        options: Default::default(),
    });
    let mut manager = Manager::from_config(&config, Status::new(&config, false), false).unwrap();
    let mut state = State::default();
    state.decks[3].loaded = Some(true);
    state.decks[3].playing = Some(false);
    state.decks[3].play_pending = Some(false);
    let pump = |manager: &mut Manager, duration: Duration| {
        let start = Instant::now();
        let mut commands = vec![];
        while start.elapsed() < duration {
            commands.extend(manager.poll(&state, true, 0, Instant::now(), &[]));
            std::thread::sleep(Duration::from_millis(10));
        }
        commands
    };
    assert!(pump(&mut manager, Duration::from_millis(100)).is_empty());
    source.send(&[0x90, 60, 127]).unwrap();
    source.send(&[0x90, 61, 127]).unwrap();
    let commands = pump(&mut manager, Duration::from_millis(100));
    assert_eq!(commands.len(), 2);
    assert!(
        commands
            .iter()
            .any(|m| m.addr == "/AutoPilot/Deck/4/PlayPause")
    );
    drop(source);
    std::thread::sleep(Duration::from_millis(1100));
    let commands = pump(&mut manager, Duration::from_millis(100));
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].addr, "/AutoPilot/Deck/4/Cue");
    assert_eq!(commands[0].args, vec![rosc::OscType::Int(0)]);
    assert!(manager.reset().is_empty());
}
