use super::*;
use crate::controller::Controller;
fn config() -> Config {
    toml::from_str(include_str!("../config/default.toml")).unwrap()
}
fn feedback(path: &str, value: i32) -> OscPacket {
    OscPacket::Message(OscMessage {
        addr: format!("/Syndicate/{path}"),
        args: vec![OscType::Int(value)],
    })
}
#[test]
fn browser_navigation_bundle_reasserts_pane_before_steps() {
    let config = config();
    let mut c = Controller::default();
    c.control(crate::browser::TRACK_BUTTON, 127).unwrap();
    let packet = command_packet(&config, c.control(crate::browser::DIAL, 2).unwrap()).unwrap();
    let wire = rosc::encoder::encode(&packet).unwrap();
    let (_, decoded) = rosc::decoder::decode_udp(&wire).unwrap();
    let OscPacket::Bundle(bundle) = decoded else {
        panic!()
    };
    assert_eq!(bundle.content.len(), 3);
    for (packet, name) in bundle.content.iter().zip(["Right", "Down", "Down"]) {
        let OscPacket::Message(m) = packet else {
            panic!()
        };
        assert_eq!(m.addr, config.address(&format!("Browser/{name}")));
        assert_eq!(m.args, vec![OscType::Int(1)]);
    }
    assert_eq!(c.state.browser_pane, Some(crate::browser::Pane::Tracks));
}
#[test]
fn verified_eject_paths_are_not_root_rewritten() {
    let mut config = config();
    config.eject_addresses = Some(std::array::from_fn(|i| {
        format!("/AutoPilot/VerifiedTestEject{}", i + 1)
    }));
    let address = config.eject_addresses.as_ref().unwrap()[0].clone();
    let packet = command_packet(
        &config,
        vec![OscMessage {
            addr: address.clone(),
            args: vec![OscType::Int(1)],
        }],
    )
    .unwrap();
    let OscPacket::Message(m) = packet else {
        panic!()
    };
    assert_eq!(m.addr, address);
}
#[test]
fn cue_cleanup_is_one_ordered_bundle_with_configured_root() {
    let config = config();
    let mut c = Controller::default();
    c.state.decks[0].loaded = Some(true);
    c.state.decks[0].playing = Some(false);
    c.state.decks[0].play_pending = Some(false);
    c.pad(92, true).unwrap();
    c.pad(93, true).unwrap();
    let packet = command_packet(&config, c.release_all()).unwrap();
    let wire = rosc::encoder::encode(&packet).unwrap();
    let (_, decoded) = rosc::decoder::decode_udp(&wire).unwrap();
    let OscPacket::Bundle(bundle) = decoded else {
        panic!()
    };
    assert_eq!(bundle.content.len(), 2);
    for (index, packet) in bundle.content.iter().enumerate() {
        let OscPacket::Message(m) = packet else {
            panic!()
        };
        assert_eq!(m.addr, config.address("Deck/1/HotCue"));
        assert_eq!(
            m.args,
            vec![OscType::Int(index as i32 + 1), OscType::Int(0)]
        );
    }
}
#[test]
fn recovery_requires_complete_fresh_transport_and_advances_epoch() {
    let config = config();
    let now = Instant::now();
    let mut session = Session::new(now);
    session.observe(&feedback("Deck/1/Loaded", 1), &config, now);
    assert!(!session.ready);
    for deck in 2..=4 {
        session.observe(&feedback(&format!("Deck/{deck}/Loaded"), 0), &config, now);
    }
    session.observe(&feedback("Deck/1/Playing", 0), &config, now);
    assert!(!session.ready);
    session.observe(&feedback("Deck/1/PlayPending", 0), &config, now);
    assert!(session.ready);
    assert!(session.expired(now + FEEDBACK_TIMEOUT));
    session.reset(now + FEEDBACK_TIMEOUT);
    assert_eq!(session.epoch, 1);
    assert!(!session.ready);
    assert!(session.last_feedback.is_none());
    assert_eq!(session.state, State::default());
    for deck in 1..=4 {
        session.observe(&feedback(&format!("Deck/{deck}/Loaded"), 0), &config, now);
    }
    assert!(session.ready);
}
#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires CoreMIDI; uses an isolated fake app and virtual source"]
fn bridge_survives_application_restart_without_replaying_controls() {
    use midir::{MidiOutput, os::unix::VirtualOutput};
    use std::sync::{Arc, atomic::Ordering};
    struct Stop {
        flag: Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<Result<()>>>,
    }
    impl Drop for Stop {
        fn drop(&mut self) {
            self.flag.store(false, Ordering::SeqCst);
            if let Some(w) = self.worker.take() {
                assert!(w.join().unwrap().is_ok());
            }
        }
    }
    fn pump(
        socket: &UdpSocket,
        feedback_addr: std::net::SocketAddr,
        duration: Duration,
    ) -> Vec<OscMessage> {
        fn flatten(packet: OscPacket, out: &mut Vec<OscMessage>) {
            match packet {
                OscPacket::Message(m) => out.push(m),
                OscPacket::Bundle(b) => {
                    for p in b.content {
                        flatten(p, out);
                    }
                }
            }
        }
        socket.set_nonblocking(true).unwrap();
        let mut observed = vec![];
        let mut buffer = [0; 65535];
        let start = Instant::now();
        while start.elapsed() < duration {
            match socket.recv_from(&mut buffer) {
                Ok((len, _)) => {
                    let (_, packet) = rosc::decoder::decode_udp(&buffer[..len]).unwrap();
                    let mut messages = vec![];
                    flatten(packet, &mut messages);
                    if messages
                        .iter()
                        .any(|m| m.addr.ends_with("/Feedback/Resend"))
                    {
                        let mut state = vec![
                            feedback("Deck/1/Loaded", 1),
                            feedback("Deck/1/Playing", 0),
                            feedback("Deck/1/PlayPending", 0),
                        ];
                        for deck in 2..=4 {
                            state.push(feedback(&format!("Deck/{deck}/Loaded"), 0));
                        }
                        state.push(OscPacket::Message(OscMessage {
                            addr: "/Syndicate/Header/BPM".into(),
                            args: vec![OscType::Float(120.0)],
                        }));
                        let packet = OscPacket::Bundle(rosc::OscBundle {
                            timetag: (0, 1).into(),
                            content: state,
                        });
                        socket
                            .send_to(&rosc::encoder::encode(&packet).unwrap(), feedback_addr)
                            .unwrap();
                    }
                    observed.extend(messages);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => (),
                Err(e) => panic!("{e}"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        observed
    }
    let name = format!("synctl app recovery test {}", std::process::id());
    let mut midi = MidiOutput::new("synctl app recovery test")
        .unwrap()
        .create_virtual(&name)
        .unwrap();
    let mut config = config();
    config.eject_midi = false;
    let app = UdpSocket::bind("127.0.0.1:0").unwrap();
    config.command_destination = app.local_addr().unwrap();
    let reserve = UdpSocket::bind("127.0.0.1:0").unwrap();
    config.feedback_bind = reserve.local_addr().unwrap();
    drop(reserve);
    let app_addr = config.command_destination;
    let feedback_addr = config.feedback_bind;
    let flag = Arc::new(AtomicBool::new(true));
    let child_flag = flag.clone();
    let worker = std::thread::spawn(move || run(&config, &name, true, 0, &child_flag, None, 0));
    let _stop = Stop {
        flag,
        worker: Some(worker),
    };
    pump(&app, feedback_addr, Duration::from_secs(1));
    midi.send(&[0x90, 92, 127]).unwrap();
    midi.send(&[0xb0, 79, 1]).unwrap();
    midi.send(&[0xb0, 79, 20]).unwrap();
    let messages = pump(&app, feedback_addr, Duration::from_millis(200));
    assert!(
        messages.iter().any(
            |m| m.addr.ends_with("/HotCue") && m.args == vec![OscType::Int(1), OscType::Int(1)]
        )
    );
    drop(app);
    std::thread::sleep(FEEDBACK_TIMEOUT + Duration::from_millis(300));
    for msg in [
        [0x80, 92, 0],
        [0x90, 84, 127],
        [0x80, 84, 0],
        [0xb0, 20, 127],
        [0xb0, 20, 0],
    ] {
        midi.send(&msg).unwrap();
    }
    std::thread::sleep(Duration::from_millis(100));
    let app = UdpSocket::bind(app_addr).unwrap();
    let recovered = pump(&app, feedback_addr, Duration::from_secs(4));
    assert!(!recovered.is_empty());
    assert!(
        recovered
            .iter()
            .all(|m| m.addr.ends_with("/Feedback/Resend"))
    );
    midi.send(&[0x90, 84, 127]).unwrap();
    midi.send(&[0x80, 84, 0]).unwrap();
    let messages = pump(&app, feedback_addr, Duration::from_millis(200));
    assert_eq!(
        messages
            .iter()
            .filter(|m| m.addr.ends_with("/PlayPause"))
            .count(),
        1
    );
}
#[test]
fn wrong_root_does_not_keep_session_alive() {
    let config = config();
    let now = Instant::now();
    let mut session = Session::new(now);
    session.observe(
        &OscPacket::Message(OscMessage {
            addr: "/SyndicateOther/Deck/1/Loaded".into(),
            args: vec![OscType::Int(0)],
        }),
        &config,
        now,
    );
    assert!(session.last_feedback.is_none());
}
#[test]
fn unconnected_command_socket_survives_receiver_restart_without_replaying() {
    let mut config = config();
    let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
    config.command_destination = receiver.local_addr().unwrap();
    let commands = Commands::new(&config, true).unwrap();
    let packet = || {
        vec![OscMessage {
            addr: "/AutoPilot/Feedback/Resend".into(),
            args: vec![OscType::Int(1)],
        }]
    };
    assert!(commands.emit(&config, packet()));
    let mut buffer = [0; 1024];
    receiver.recv_from(&mut buffer).unwrap();
    drop(receiver);
    assert!(commands.emit(&config, packet()));
    let receiver = UdpSocket::bind(config.command_destination).unwrap();
    receiver.set_nonblocking(true).unwrap();
    assert_eq!(
        receiver.recv_from(&mut buffer).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    assert!(commands.emit(&config, packet()));
    receiver.set_nonblocking(false).unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    assert!(receiver.recv_from(&mut buffer).is_ok());
}
