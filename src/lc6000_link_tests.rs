use super::*;
#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires CoreMIDI; uses two virtual LC6000 inputs and isolated LED outputs"]
fn two_devices_select_decks_and_receive_independent_led_feedback() {
    use midir::{
        MidiInput,
        os::unix::{VirtualInput, VirtualOutput},
    };
    let a = format!("LC6000 test A {}", std::process::id());
    let b = format!("LC6000 test B {}", std::process::id());
    let mut source_a = MidiOutput::new("LC6000 test source A")
        .unwrap()
        .create_virtual(&a)
        .unwrap();
    let mut source_b = MidiOutput::new("LC6000 test source B")
        .unwrap()
        .create_virtual(&b)
        .unwrap();
    let (tx_a, rx_a) = mpsc::channel();
    let (tx_b, rx_b) = mpsc::channel();
    let _dest_a = MidiInput::new("LC6000 test output A")
        .unwrap()
        .create_virtual(
            &a,
            move |_, bytes, _| {
                let _ = tx_a.send(bytes.to_vec());
            },
            (),
        )
        .unwrap();
    let _dest_b = MidiInput::new("LC6000 test output B")
        .unwrap()
        .create_virtual(
            &b,
            move |_, bytes, _| {
                let _ = tx_b.send(bytes.to_vec());
            },
            (),
        )
        .unwrap();
    crate::midi::poll_platform_events();
    let input = MidiInput::new("LC6000 test discovery").unwrap();
    let output = MidiOutput::new("LC6000 test discovery").unwrap();
    let input_id = |name: &str| {
        input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).unwrap() == name)
            .unwrap()
            .id()
    };
    let output_id = |name: &str| {
        output
            .ports()
            .into_iter()
            .find(|p| output.port_name(p).unwrap() == name)
            .unwrap()
            .id()
    };
    let configs = vec![
        Lc6000Config {
            initial_deck: 1,
            input_id: Some(input_id(&a)),
            output_id: Some(output_id(&a)),
        },
        Lc6000Config {
            initial_deck: 2,
            input_id: Some(input_id(&b)),
            output_id: Some(output_id(&b)),
        },
    ];
    let config = toml::from_str(include_str!("../config/default.toml")).unwrap();
    let mut hub = Hub::new(&configs, Status::new(&config, true), true);
    let mut state = State::default();
    for d in &mut state.decks {
        d.loaded = Some(true);
        d.playing = Some(false);
        d.play_pending = Some(false);
    }
    let pump = |hub: &mut Hub, duration: Duration| {
        let start = Instant::now();
        let mut messages = vec![];
        while start.elapsed() < duration {
            messages.extend(hub.poll(&state, true, 1, Instant::now()));
            std::thread::sleep(Duration::from_millis(10));
        }
        messages
    };
    pump(&mut hub, Duration::from_millis(300));
    assert!(hub.slots.iter().all(|s| s.input.is_connected()));
    assert_ne!(
        hub.slots[0].input.selected_id(),
        hub.slots[1].input.selected_id()
    );
    for message in [
        [0x90, 26, 127],
        [0x90, 23, 127],
        [0x80, 23, 0],
        [0x80, 26, 0],
        [0x90, 35, 127],
        [0x80, 35, 0],
    ] {
        source_a.send(&message).unwrap();
    }
    assert!(pump(&mut hub, Duration::from_millis(200)).is_empty());
    source_a.send(&[0x90, 1, 127]).unwrap();
    source_b.send(&[0x90, 1, 127]).unwrap();
    let messages = pump(&mut hub, Duration::from_millis(200));
    assert!(
        messages
            .iter()
            .any(|m| m.addr == "/AutoPilot/Deck/4/PlayPause")
    );
    assert!(
        messages
            .iter()
            .any(|m| m.addr == "/AutoPilot/Deck/2/PlayPause")
    );
    assert_eq!(messages.len(), 2);
    assert!(rx_a.try_iter().any(|m| m == vec![0x90, 40, 17]));
    assert!(rx_b.try_iter().any(|m| m == vec![0x90, 40, 4]));
    drop(source_a);
    std::thread::sleep(Duration::from_millis(1100));
    pump(&mut hub, Duration::from_millis(100));
    assert!(!hub.slots[0].input.is_connected());
    assert!(hub.slots[1].input.is_connected());
    assert_eq!(hub.slots[0].control.deck, 3);
}
