use crate::{
    config::Config,
    controller::Controller,
    display,
    feedback::State,
    input_link::InputLink,
    midi::{self, Event},
    recovery::Retry,
};
use anyhow::{Context, Result};
use rosc::{OscMessage, OscPacket, OscType};
use std::{
    io::ErrorKind,
    net::UdpSocket,
    sync::{atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

fn command_packet(config: &Config, messages: Vec<OscMessage>) -> Option<OscPacket> {
    let mut packets: Vec<_> = messages
        .into_iter()
        .map(|mut message| {
            if !config
                .eject_addresses
                .as_ref()
                .is_some_and(|addresses| addresses.contains(&message.addr))
                && let Some(suffix) = message.addr.strip_prefix("/AutoPilot/")
            {
                message.addr = config.address(suffix);
            }
            OscPacket::Message(message)
        })
        .collect();
    match packets.len() {
        0 => None,
        1 => packets.pop(),
        _ => Some(OscPacket::Bundle(rosc::OscBundle {
            timetag: (0, 1).into(),
            content: packets,
        })),
    }
}
fn matches_root(packet: &OscPacket, root: &str) -> bool {
    match packet {
        OscPacket::Message(message) => message
            .addr
            .strip_prefix(root)
            .is_some_and(|s| s.starts_with('/')),
        OscPacket::Bundle(bundle) => bundle.content.iter().any(|p| matches_root(p, root)),
    }
}

/// Unconnected UDP avoids sticky ICMP errors from an absent/restarted local app.
/// There is intentionally no retry queue for commands: a late play/load/eject is unsafe.
struct Commands {
    socket: Option<UdpSocket>,
}
impl Commands {
    fn new(config: &Config, live: bool) -> Result<Self> {
        let socket = if live {
            let socket = UdpSocket::bind(if config.command_destination.is_ipv4() {
                "0.0.0.0:0"
            } else {
                "[::]:0"
            })?;
            socket.set_write_timeout(Some(Duration::from_millis(100)))?;
            Some(socket)
        } else {
            None
        };
        Ok(Self { socket })
    }
    fn emit(&self, config: &Config, messages: Vec<OscMessage>) -> bool {
        let Some(packet) = command_packet(config, messages) else {
            return true;
        };
        let result = (|| -> Result<()> {
            if let Some(socket) = &self.socket {
                socket.send_to(&rosc::encoder::encode(&packet)?, config.command_destination)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                println!(
                    "{} {packet:?}",
                    if self.socket.is_some() {
                        "SENT"
                    } else {
                        "WOULD SEND"
                    }
                );
                true
            }
            Err(error) => {
                eprintln!("OSC send failed: {error:#}. Command discarded; requesting fresh state.");
                false
            }
        }
    }
}

const FEEDBACK_TIMEOUT: Duration = Duration::from_secs(8);
const RESEND_INTERVAL: Duration = Duration::from_secs(3);
struct Session {
    controller: Controller,
    last_feedback: Option<Instant>,
    ready: bool,
    next_resend: Instant,
    epoch: u64,
}
impl Session {
    fn new(config: &Config, now: Instant) -> Self {
        Self {
            controller: Controller::new(
                config.eject_addresses.clone(),
                config.master_bpm_step,
                config.eject_midi,
                config.volume_step,
            ),
            last_feedback: None,
            ready: false,
            next_resend: now,
            epoch: 0,
        }
    }
    fn reset(&mut self, config: &Config, now: Instant) -> Vec<OscMessage> {
        // Release only cues held by this instance, once, at the loss boundary.
        // Never retain releases to send to a later application session.
        let releases = self.controller.release_all();
        self.controller.cancel_pending_controls();
        let epoch = self.epoch.wrapping_add(1);
        *self = Self::new(config, now);
        self.epoch = epoch;
        releases
    }
    fn expired(&self, now: Instant) -> bool {
        self.last_feedback
            .is_some_and(|time| now.duration_since(time) >= FEEDBACK_TIMEOUT)
    }
    fn observe(&mut self, packet: &OscPacket, config: &Config, now: Instant) {
        if !matches_root(packet, &config.address_root) {
            return;
        }
        self.controller.feedback(packet, &config.address_root);
        self.last_feedback = Some(now);
        let ready = self.controller.state.decks.iter().all(|deck| {
            deck.loaded == Some(false)
                || (deck.loaded == Some(true)
                    && deck.playing.is_some()
                    && deck.play_pending.is_some())
        });
        if ready && !self.ready {
            println!("Application feedback synchronized; controls enabled.");
        }
        self.ready = ready;
    }
}
fn reset_session(
    session: &mut Session,
    config: &Config,
    commands: &Commands,
    now: Instant,
    reason: &str,
) {
    let releases = session.reset(config, now);
    commands.emit(config, releases);
    eprintln!(
        "Control state cleared: {reason}. Pending actions discarded; waiting for fresh feedback."
    );
}
fn open_feedback(config: &Config) -> Result<UdpSocket> {
    let socket = UdpSocket::bind(config.feedback_bind)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

pub fn run(
    config: &Config,
    port: &str,
    live: bool,
    seconds: u64,
    running: &AtomicBool,
    presentation_port: Option<&str>,
    status_port: u16,
) -> Result<()> {
    // Binding/configuration conflicts remain explicit startup errors; runtime device loss is recoverable.
    let mut feedback = Some(
        open_feedback(config)
            .context("Cannot bind feedback: stop another bridge/display/listen process first")?,
    );
    let commands = Commands::new(config, live)?;
    let start = Instant::now();
    let status = crate::status::Status::new(config, live);
    let _status_server = if status_port == 0 {
        None
    } else {
        match crate::status::Server::start(status_port, status.clone()) {
            Ok(server) => {
                println!("Status UI: http://{}/", server.address);
                Some(server)
            }
            Err(error) => {
                eprintln!("Status UI unavailable: {error:#}. Bridge controls remain active.");
                None
            }
        }
    };
    if presentation_port.is_none() {
        status.component("display", "disabled", "Controls-only mode");
        status.component("leds", "disabled", "Controls-only mode");
    }
    let mut last_status = start - Duration::from_secs(1);
    let mut input = InputLink::new(port, start);
    let mut lc6000 = crate::lc6000_link::Hub::new(&config.lc6000, status.clone(), live);
    let mut session = Session::new(config, start);
    let mut feedback_retry = Retry::new(start);
    let mut presentation_retry = Retry::new(start);
    let mut presentation = None;
    let mut eject_retry = Retry::new(start);
    let mut eject_midi = None;
    let eject_enabled = live && config.eject_midi && config.eject_addresses.is_none();
    if !eject_enabled {
        status.component("eject", "disabled", "Virtual MIDI eject is not in use");
    }
    let mut buffer = [0; 65535];
    println!(
        "{} bridge; input {port}; feedback {}. Automatic recovery enabled. Ctrl-C stops.",
        if live { "LIVE" } else { "DRY-RUN" },
        config.feedback_bind
    );
    println!("Row: PLAY | LOOP | /2 | x2 | SEEK BACK | SEEK FORWARD | MASTER | SYNC");
    while midi::active(start, seconds, running) {
        let now = Instant::now();
        // Expire before reading a recovered sender, so stale pending state cannot leak across a gap.
        if session.expired(now) {
            reset_session(
                &mut session,
                config,
                &commands,
                now,
                "application feedback timed out",
            );
        }
        let generation = input.generation;
        let events = input.poll(now);
        // Events collected while offline must not become valid merely because fresh
        // feedback arrives later in this iteration.
        let accept_events = session.ready && input.generation == generation;
        if input.generation != generation {
            reset_session(
                &mut session,
                config,
                &commands,
                now,
                "MIDI connection changed",
            );
        }
        if feedback.is_none() && feedback_retry.due(now) {
            match open_feedback(config) {
                Ok(socket) => {
                    feedback = Some(socket);
                    feedback_retry.reset(now);
                    session.next_resend = now;
                    println!("Feedback socket reopened.");
                }
                Err(error) => {
                    eprintln!("Feedback socket unavailable: {error}; retrying.");
                    feedback_retry.failed(now);
                }
            }
        }
        let mut receive_failed = false;
        if let Some(socket) = &feedback {
            for _ in 0..128 {
                match socket.recv_from(&mut buffer) {
                    Ok((len, peer)) if peer.ip() == config.command_destination.ip() => {
                        if let Ok(([], packet)) = rosc::decoder::decode_udp(&buffer[..len]) {
                            session.observe(&packet, config, now);
                        }
                    }
                    Ok(_) => (),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => {
                        eprintln!("Feedback receive failed: {error}; reopening socket.");
                        receive_failed = true;
                        break;
                    }
                }
            }
        }
        if receive_failed {
            feedback = None;
            feedback_retry.failed(now);
            reset_session(
                &mut session,
                config,
                &commands,
                now,
                "feedback socket failed",
            );
        }
        if live && now >= session.next_resend {
            let sent = commands.emit(
                config,
                vec![OscMessage {
                    addr: config.address("Feedback/Resend"),
                    args: vec![OscType::Int(1)],
                }],
            );
            if !sent {
                reset_session(&mut session, config, &commands, now, "OSC transport failed");
            }
            session.next_resend = now + RESEND_INTERVAL;
        }
        for bytes in events {
            // Discard rather than buffer all input during recovery, including encoder zero values.
            if !accept_events || !session.ready || !input.is_connected() {
                continue;
            }
            let result = match midi::decode(&bytes) {
                Event::Pad { note, pressed, .. } => session.controller.pad(note, pressed),
                Event::Control { cc, value } => session.controller.control(cc, value),
                _ => continue,
            };
            match result {
                Ok(messages) => {
                    if !commands.emit(config, messages) {
                        reset_session(&mut session, config, &commands, now, "OSC command failed");
                    }
                }
                Err(reason) => eprintln!("Ignored input {bytes:?}: {reason}"),
            }
        }
        let lc_messages = lc6000.poll(&session.controller.state, session.ready, session.epoch, now);
        if !commands.emit(config, lc_messages) {
            reset_session(
                &mut session,
                config,
                &commands,
                now,
                "LC6000 OSC command failed",
            );
        }
        if session.ready && input.is_connected() {
            match session.controller.poll_controls(now) {
                Ok(messages) => {
                    if !commands.emit(config, messages) {
                        reset_session(
                            &mut session,
                            config,
                            &commands,
                            now,
                            "OSC control update failed",
                        );
                    }
                }
                Err(reason) => eprintln!("Control update: {reason}"),
            }
        }
        // Optional eject output has its own lifecycle. An unavailable port never queues an eject.
        if eject_enabled && eject_midi.is_none() && eject_retry.due(now) {
            match crate::eject_midi::EjectMidi::open() {
                Ok(output) => {
                    eject_midi = Some(output);
                    eject_retry.reset(now);
                    println!("Eject MIDI output connected.");
                    status.component(
                        "eject",
                        "online",
                        "Port available; app mapping not verified",
                    );
                }
                Err(error) => {
                    status.component("eject", "waiting", &format!("{error:#}"));
                    eprintln!("Eject MIDI unavailable: {error:#}; retrying.");
                    eject_retry.failed(now);
                }
            }
        }
        for deck in session.controller.take_midi_ejects() {
            if let Some(output) = &mut eject_midi {
                if let Err(error) = output.fire(deck, now) {
                    status.component("eject", "waiting", &format!("Send failed: {error:#}"));
                    eprintln!("Eject MIDI send failed: {error:#}; request discarded.");
                    eject_midi = None;
                    eject_retry.failed(now);
                }
            } else if live {
                eprintln!("Eject request discarded: MIDI output unavailable.");
            } else {
                println!("WOULD SEND MIDI eject deck {}", deck + 1);
            }
        }
        if let Some(output) = &mut eject_midi
            && let Err(error) = output.poll(now)
        {
            status.component("eject", "waiting", &format!("Release failed: {error:#}"));
            eprintln!("Eject MIDI release failed: {error:#}; reopening output.");
            eject_midi = None;
            eject_retry.failed(now);
        }
        session.controller.refresh_holds(now);
        // Only join a finished worker here. USB never blocks this loop.
        if presentation.as_ref().is_some_and(
            |(_, worker): &(
                mpsc::SyncSender<display::Snapshot>,
                std::thread::JoinHandle<Result<()>>,
            )| worker.is_finished(),
        ) {
            status.component(
                "display",
                "waiting",
                "Presentation worker stopped; restarting",
            );
            status.component("leds", "waiting", "Presentation worker stopped; restarting");
            let (sender, worker) = presentation.take().unwrap();
            drop(sender);
            match worker.join() {
                Ok(Ok(())) => eprintln!("Presentation worker stopped; restarting."),
                Ok(Err(error)) => eprintln!("Presentation worker failed: {error:#}; restarting."),
                Err(_) => eprintln!("Presentation worker panicked; restarting."),
            }
            presentation_retry.failed(now);
        }
        if let Some(name) = presentation_port
            && presentation.is_none()
            && presentation_retry.due(now)
        {
            match display::spawn_worker(name.into(), status.clone()) {
                Ok(worker) => {
                    presentation = Some(worker);
                    presentation_retry.reset(now);
                }
                Err(error) => {
                    eprintln!("Cannot start presentation worker: {error:#}; retrying.");
                    presentation_retry.failed(now);
                }
            }
        }
        if let Some((sender, _)) = &presentation {
            let state = if input.is_connected() {
                session.controller.state.clone()
            } else {
                State::default()
            };
            let _ = sender.try_send(display::Snapshot {
                state,
                input_generation: input.generation,
            });
        }
        if last_status.elapsed() >= Duration::from_millis(250) {
            status.component(
                "midi",
                if input.is_connected() {
                    "online"
                } else {
                    "waiting"
                },
                input
                    .last_error
                    .as_deref()
                    .unwrap_or(if input.is_connected() {
                        port
                    } else {
                        "Waiting for MIDI input"
                    }),
            );
            status.component(
                "app",
                if session.ready { "online" } else { "waiting" },
                if session.ready {
                    "Transport feedback synchronized"
                } else if session.last_feedback.is_some() {
                    "Partial feedback; waiting for all deck transport fields"
                } else {
                    "Waiting for OSC feedback; requesting state every 3 seconds"
                },
            );
            status.update(
                &session.controller.state,
                session.ready && (input.is_connected() || lc6000.connected()),
                input.generation,
                session.last_feedback,
            );
            last_status = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(input);
    commands.emit(config, lc6000.reset());
    drop(lc6000);
    commands.emit(config, session.controller.release_all());
    drop(eject_midi);
    if let Some((sender, worker)) = presentation {
        drop(sender);
        match worker.join() {
            Ok(Err(error)) => eprintln!("Presentation shutdown: {error:#}"),
            Err(_) => eprintln!("Presentation worker panicked on shutdown"),
            _ => (),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let mut controller = Controller::default();
        controller
            .control(crate::browser::TRACK_BUTTON, 127)
            .unwrap();
        let packet = command_packet(
            &config,
            controller.control(crate::browser::DIAL, 2).unwrap(),
        )
        .unwrap();
        let wire = rosc::encoder::encode(&packet).unwrap();
        let (_, decoded) = rosc::decoder::decode_udp(&wire).unwrap();
        let OscPacket::Bundle(bundle) = decoded else {
            panic!()
        };
        assert_eq!(bundle.content.len(), 3);
        for (packet, name) in bundle.content.iter().zip(["Right", "Down", "Down"]) {
            let OscPacket::Message(message) = packet else {
                panic!()
            };
            assert_eq!(message.addr, config.address(&format!("Browser/{name}")));
            assert_eq!(message.args, vec![OscType::Int(1)]);
        }
        assert_eq!(
            controller.state.browser_pane,
            Some(crate::browser::Pane::Tracks)
        );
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
        let OscPacket::Message(message) = packet else {
            panic!()
        };
        assert_eq!(message.addr, address);
    }
    #[test]
    fn cue_cleanup_is_one_ordered_bundle_with_configured_root() {
        let config = config();
        let mut controller = Controller::default();
        controller.state.decks[0].loaded = Some(true);
        controller.state.decks[0].playing = Some(false);
        controller.state.decks[0].play_pending = Some(false);
        controller.pad(92, true).unwrap();
        controller.pad(93, true).unwrap();
        let packet = command_packet(&config, controller.release_all()).unwrap();
        let wire = rosc::encoder::encode(&packet).unwrap();
        let (_, decoded) = rosc::decoder::decode_udp(&wire).unwrap();
        let OscPacket::Bundle(bundle) = decoded else {
            panic!()
        };
        assert_eq!(bundle.content.len(), 2);
        for (index, packet) in bundle.content.iter().enumerate() {
            let OscPacket::Message(message) = packet else {
                panic!()
            };
            assert_eq!(message.addr, config.address("Deck/1/HotCue"));
            assert_eq!(
                message.args,
                vec![OscType::Int(index as i32 + 1), OscType::Int(0)]
            );
        }
    }
    #[test]
    fn recovery_requires_complete_fresh_transport_and_clears_all_pending_controls() {
        let config = config();
        let now = Instant::now();
        let mut session = Session::new(&config, now);
        session.observe(&feedback("Deck/1/Loaded", 1), &config, now);
        assert!(!session.ready);
        for deck in 2..=4 {
            session.observe(&feedback(&format!("Deck/{deck}/Loaded"), 0), &config, now);
        }
        session.observe(&feedback("Deck/1/Playing", 0), &config, now);
        assert!(!session.ready);
        session.observe(&feedback("Deck/1/PlayPending", 0), &config, now);
        assert!(session.ready);
        session.controller.pad(92, true).unwrap();
        session.controller.control(9, 127).unwrap();
        session.controller.state.master_bpm = Some(120.0);
        session.controller.control(79, 1).unwrap();
        session.controller.control(79, 10).unwrap();
        assert!(session.expired(now + FEEDBACK_TIMEOUT));
        let releases = session.reset(&config, now + FEEDBACK_TIMEOUT);
        assert_eq!(releases.len(), 1);
        assert!(releases[0].addr.ends_with("/HotCue"));
        assert!(!session.ready);
        assert!(session.last_feedback.is_none());
        assert!(session.controller.state.browser_pane.is_none());
        assert!(
            session
                .controller
                .poll_controls(now + FEEDBACK_TIMEOUT)
                .unwrap()
                .is_empty()
        );
        assert!(session.controller.take_midi_ejects().is_empty());
        assert!(session.reset(&config, now).is_empty());
        for deck in 1..=4 {
            session.observe(&feedback(&format!("Deck/{deck}/Loaded"), 0), &config, now);
        }
        assert!(session.ready);
        assert!(!session.controller.control(9, 127).unwrap().is_empty());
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
                if let Some(worker) = self.worker.take() {
                    assert!(worker.join().unwrap().is_ok());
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
                    Err(error) if error.kind() == ErrorKind::WouldBlock => (),
                    Err(error) => panic!("{error}"),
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
        config.lc6000.clear();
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
        assert!(messages.iter().any(
            |m| m.addr.ends_with("/HotCue") && m.args == vec![OscType::Int(1), OscType::Int(1)]
        ));
        drop(app);
        std::thread::sleep(FEEDBACK_TIMEOUT + Duration::from_millis(300));
        midi.send(&[0x80, 92, 0]).unwrap();
        midi.send(&[0x90, 84, 127]).unwrap();
        midi.send(&[0x80, 84, 0]).unwrap();
        midi.send(&[0xb0, 20, 127]).unwrap();
        midi.send(&[0xb0, 20, 0]).unwrap();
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
        let mut session = Session::new(&config, now);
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
}
