use crate::{config::Config, devices::Manager, feedback::State, midi, recovery::Retry};
use anyhow::{Context, Result};
use rosc::{OscMessage, OscPacket, OscType};
use std::{
    io::ErrorKind,
    net::UdpSocket,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

fn command_packet(config: &Config, messages: Vec<OscMessage>) -> Option<OscPacket> {
    let mut packets: Vec<_> = messages
        .into_iter()
        .map(|mut message| {
            if !config
                .eject_addresses
                .as_ref()
                .is_some_and(|a| a.contains(&message.addr))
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
        OscPacket::Message(m) => m
            .addr
            .strip_prefix(root)
            .is_some_and(|s| s.starts_with('/')),
        OscPacket::Bundle(b) => b.content.iter().any(|p| matches_root(p, root)),
    }
}
/// Unconnected UDP avoids sticky ICMP errors. Commands are never queued for replay.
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
/// Application state only. Device-local intent and held controls belong to modules.
struct Session {
    state: State,
    last_feedback: Option<Instant>,
    ready: bool,
    next_resend: Instant,
    epoch: u64,
}
impl Session {
    fn new(now: Instant) -> Self {
        Self {
            state: State::default(),
            last_feedback: None,
            ready: false,
            next_resend: now,
            epoch: 0,
        }
    }
    fn reset(&mut self, now: Instant) {
        let epoch = self.epoch.wrapping_add(1);
        *self = Self::new(now);
        self.epoch = epoch;
    }
    fn expired(&self, now: Instant) -> bool {
        self.last_feedback
            .is_some_and(|time| now.duration_since(time) >= FEEDBACK_TIMEOUT)
    }
    fn observe(&mut self, packet: &OscPacket, config: &Config, now: Instant) {
        if !matches_root(packet, &config.address_root) {
            return;
        }
        self.state.apply_packet(packet, &config.address_root);
        self.last_feedback = Some(now);
        let ready = self.state.decks.iter().all(|d| {
            d.loaded == Some(false)
                || (d.loaded == Some(true) && d.playing.is_some() && d.play_pending.is_some())
        });
        if ready && !self.ready {
            println!("Application feedback synchronized; controls enabled.");
        }
        self.ready = ready;
    }
}
fn reset_session(
    session: &mut Session,
    controllers: &mut Manager,
    config: &Config,
    commands: &Commands,
    now: Instant,
    reason: &str,
) {
    session.reset(now);
    // Best-effort release at the loss boundary only; never replay into a later session.
    commands.emit(config, controllers.invalidate(session.epoch));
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
    let mut controllers =
        Manager::for_bridge(config, port, presentation_port, status.clone(), live)?;
    let mut session = Session::new(start);
    let mut feedback_retry = Retry::new(start);
    let mut last_status = start - Duration::from_secs(1);
    let mut buffer = [0; 65535];
    println!(
        "{} bridge; feedback {}. Controller modules recover independently. Ctrl-C stops.",
        if live { "LIVE" } else { "DRY-RUN" },
        config.feedback_bind
    );
    while midi::active(start, seconds, running) {
        let now = Instant::now();
        if session.expired(now) {
            reset_session(
                &mut session,
                &mut controllers,
                config,
                &commands,
                now,
                "application feedback timed out",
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
                &mut controllers,
                config,
                &commands,
                now,
                "feedback socket failed",
            );
        }
        if live && now >= session.next_resend {
            if !commands.emit(
                config,
                vec![OscMessage {
                    addr: config.address("Feedback/Resend"),
                    args: vec![OscType::Int(1)],
                }],
            ) {
                reset_session(
                    &mut session,
                    &mut controllers,
                    config,
                    &commands,
                    now,
                    "OSC transport failed",
                );
            }
            session.next_resend = now + RESEND_INTERVAL;
        }
        let messages = controllers.poll(&session.state, session.ready, session.epoch, now, &[]);
        if !commands.emit(config, messages) {
            reset_session(
                &mut session,
                &mut controllers,
                config,
                &commands,
                now,
                "Controller module OSC command failed",
            );
        }
        if controllers.take_resync_request() {
            session.next_resend = now;
        }
        if last_status.elapsed() >= Duration::from_millis(250) {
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
                &session.state,
                session.ready && controllers.connected(),
                controllers.generation(),
                session.last_feedback,
            );
            last_status = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    commands.emit(config, controllers.reset());
    drop(controllers);
    Ok(())
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
