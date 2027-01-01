//! Make Syndicate the Pro DJ Link tempo master.
//!
//! Syndicate always joins Ableton Link. This module joins the same Link session and appears on the
//! DJ Link network as a virtual player (player number 1–4). While it is tempo master, players in
//! BEAT SYNC follow its tempo (status packets) and beat phase (beat packets). A DJ can still press
//! MASTER on a player; we hand over and take the role back once nobody holds it.
pub mod clock;
pub mod packets;
pub mod vcdj;

use anyhow::{Context, Result, bail};
use clock::{Clock, LinkClock};
use packets::Identity;
use serde::Deserialize;
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use vcdj::{Brain, Fatal, Outgoing};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DjLinkConfig {
    /// Start the virtual player together with `synctl run` (default on).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Player number 1–4 not used by a real player (needed to send status and be master).
    #[serde(default = "default_player")]
    pub player_number: u8,
    #[serde(default = "default_name")]
    pub name: String,
    /// Local IPv4 address on the DJ Link network; empty = auto (link-local / first private).
    #[serde(default)]
    pub interface: String,
    /// Take the master role whenever no other device holds it.
    #[serde(default = "default_true")]
    pub take_master: bool,
    /// Report playing even with no other Link peer (for tests without Syndicate).
    #[serde(default)]
    pub always_play: bool,
    /// Shift beat packets later (+) or earlier (-) relative to the Link timeline, in ms.
    #[serde(default)]
    pub latency_ms: f64,
    /// Player numbers to switch into BEAT SYNC when they appear, e.g. [1, 2].
    #[serde(default)]
    pub sync_players: Vec<u8>,
    /// Two-way sync with Syndicate: while a player is tempo master, take Syndicate NET master and
    /// drive Ableton Link from that player, so Syndicate shows FOLLOW. Requires ENABLE SYNDICATE NET.
    /// Default on.
    #[serde(default = "default_true")]
    pub syndicate_net: bool,
}
fn default_player() -> u8 {
    3
}
fn default_name() -> String {
    "Syndicate".into()
}
fn default_true() -> bool {
    true
}
impl Default for DjLinkConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            player_number: default_player(),
            name: default_name(),
            interface: String::new(),
            take_master: true,
            always_play: false,
            latency_ms: 0.0,
            sync_players: vec![],
            syndicate_net: true,
        }
    }
}
impl DjLinkConfig {
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            (1..=4).contains(&self.player_number),
            "djlink.player_number must be 1–4 (a number no real player uses)"
        );
        anyhow::ensure!(
            !self.name.is_empty() && self.name.len() <= packets::NAME_LEN && self.name.is_ascii(),
            "djlink.name must be 1–20 ASCII characters"
        );
        anyhow::ensure!(
            self.latency_ms.is_finite() && self.latency_ms.abs() <= 250.0,
            "djlink.latency_ms must be within ±250 ms"
        );
        anyhow::ensure!(
            self.sync_players
                .iter()
                .all(|&n| (1..=6).contains(&n) && n != self.player_number),
            "djlink.sync_players must list other player numbers 1–6"
        );
        if !self.interface.is_empty() {
            self.interface
                .parse::<Ipv4Addr>()
                .context("djlink.interface must be an IPv4 address")?;
        }
        Ok(())
    }
}

/// Shared, read-only view for logs and the status page.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub master: bool,
    /// Syndicate NET role when enabled: "off", "Syndicate leads", "requesting", "synctl leads".
    pub syndicate_net: String,
    pub tempo: f64,
    pub link_peers: u64,
    pub players: Vec<String>,
}

struct Interface {
    ip: Ipv4Addr,
    broadcast: Ipv4Addr,
    mac: [u8; 6],
    name: String,
}

fn pick_interface(wanted: &str) -> Result<Interface> {
    let wanted: Option<Ipv4Addr> = (!wanted.is_empty()).then(|| wanted.parse()).transpose()?;
    let mut candidates = vec![];
    for i in if_addrs::get_if_addrs().context("cannot list network interfaces")? {
        if let if_addrs::IfAddr::V4(v4) = &i.addr {
            if v4.ip.is_loopback() {
                continue;
            }
            let broadcast = v4
                .broadcast
                .unwrap_or_else(|| Ipv4Addr::from(u32::from(v4.ip) | !u32::from(v4.netmask)));
            candidates.push((i.name.clone(), v4.ip, broadcast));
        }
    }
    let rank = |ip: &Ipv4Addr| {
        if ip.is_link_local() {
            0
        } else if ip.is_private() {
            1
        } else {
            2
        }
    };
    candidates.sort_by_key(|(_, ip, _)| rank(ip));
    let chosen = match wanted {
        Some(w) => candidates.into_iter().find(|(_, ip, _)| *ip == w),
        None => candidates.into_iter().next(),
    };
    let Some((name, ip, broadcast)) = chosen else {
        bail!("no usable IPv4 interface for DJ Link (check djlink.interface)");
    };
    let mac = mac_address::mac_address_by_name(&name)
        .ok()
        .flatten()
        .map(|m| m.bytes())
        .unwrap_or([0x02, 0x53, 0x59, 0x4e, 0x44, 0x01]);
    Ok(Interface {
        ip,
        broadcast,
        mac,
        name,
    })
}

fn bind(port: u16) -> Result<UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(unix)]
    s.set_reuse_port(true)?;
    s.set_broadcast(true)?;
    s.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())
        .with_context(|| {
            format!(
                "cannot bind UDP port {port} (is rekordbox or another DJ Link tool running here?)"
            )
        })?;
    let s: UdpSocket = s.into();
    s.set_nonblocking(true)?;
    Ok(s)
}

struct Net {
    announce: UdpSocket,
    beat: UdpSocket,
    status: UdpSocket,
}

impl Net {
    fn send(&self, o: &Outgoing) {
        let sock = match o.to.port() {
            packets::ANNOUNCE_PORT => &self.announce,
            packets::BEAT_PORT => &self.beat,
            _ => &self.status,
        };
        let _ = sock.send_to(&o.bytes, o.to);
    }
}

fn recv(sock: &UdpSocket, buf: &mut [u8]) -> Option<(usize, Ipv4Addr)> {
    match sock.recv_from(buf) {
        Ok((n, std::net::SocketAddr::V4(a))) => Some((n, *a.ip())),
        Ok(_) => None,
        Err(e) if e.kind() == ErrorKind::WouldBlock => None,
        Err(_) => None,
    }
}

fn log(message: &str) {
    eprintln!("djlink: {message}");
}

/// Run the virtual player until `running` is cleared.
pub fn run(
    cfg: &DjLinkConfig,
    running: &AtomicBool,
    snapshot: Option<Arc<Mutex<Snapshot>>>,
) -> Result<()> {
    cfg.validate()?;
    let iface = pick_interface(&cfg.interface)?;
    let id = Identity {
        name: cfg.name.clone(),
        number: cfg.player_number,
        mac: iface.mac,
        ip: iface.ip.octets(),
    };
    log(&format!(
        "player {} \"{}\" on {} ({}, broadcast {})",
        id.number, id.name, iface.name, iface.ip, iface.broadcast
    ));
    let net = Net {
        announce: bind(packets::ANNOUNCE_PORT)?,
        beat: bind(packets::BEAT_PORT)?,
        status: bind(packets::STATUS_PORT)?,
    };
    let bcast = |port| SocketAddrV4::new(iface.broadcast, port);
    let clock = Arc::new(LinkClock::new(120.0));
    let mut brain = Brain::new(id.clone(), cfg.take_master);
    brain.sync_players = cfg.sync_players.clone();
    let mut snet = if cfg.syndicate_net {
        let s = crate::snet::Snet::open(iface.ip, &cfg.name)?;
        log(&format!(
            "Syndicate NET joined as \"{}\" ({})",
            s.session.name, s.session.id
        ));
        Some(s)
    } else {
        None
    };
    let latency_us = (cfg.latency_ms * 1000.0).round() as i64;
    let mut buf = [0u8; 2048];

    // Join the network: hello x3, then claim our number in three stages (3 packets each, 300 ms).
    let mut startup: Vec<Vec<u8>> = (0..3).map(|_| packets::hello(&id)).collect();
    startup.extend((1..=3).map(|c| packets::claim1(&id, c)));
    startup.extend((1..=3).map(|c| packets::claim2(&id, c)));
    startup.extend((1..=3).map(|c| packets::claim3(&id, c)));
    for p in startup {
        net.send(&Outgoing {
            to: bcast(packets::ANNOUNCE_PORT),
            bytes: p,
        });
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            if let Some((n, from)) = recv(&net.announce, &mut buf)
                && let Some(a) = packets::parse_announce(&buf[..n])
                && let Err(Fatal::NumberInUse(num)) = brain.on_announce(&a, from, Instant::now())
            {
                bail!(
                    "player number {num} is already in use on the network; set djlink.player_number"
                );
            }
            thread::sleep(Duration::from_millis(5));
        }
        if !running.load(Ordering::Relaxed) {
            return Ok(());
        }
    }
    log("joined the DJ Link network");

    // Beat sender: one packet per Link beat, broadcast to port 50001.
    let beat_running = Arc::new(AtomicBool::new(true));
    // A dup of the non-blocking socket: send-only (UDP sends do not block in practice).
    let beat_sock = net.beat.try_clone()?;
    let beat_thread = {
        let (clock, id, flag) = (clock.clone(), id.clone(), beat_running.clone());
        let (to, always, offset) = (bcast(packets::BEAT_PORT), cfg.always_play, cfg.latency_ms);
        thread::spawn(move || beat_loop(&*clock, &id, &beat_sock, to, always, offset, &flag))
    };

    let mut next_keepalive = Instant::now();
    let mut next_status = Instant::now();
    let mut last_master = None;
    let result = (|| -> Result<()> {
        while running.load(Ordering::Relaxed) {
            let now = Instant::now();
            while let Some((n, from)) = recv(&net.announce, &mut buf) {
                if let Some(a) = packets::parse_announce(&buf[..n]) {
                    match brain.on_announce(&a, from, now) {
                        Ok(out) => out.iter().for_each(|o| net.send(o)),
                        Err(Fatal::NumberInUse(num)) => {
                            bail!("{} ({from}) also uses player number {num}", a.name)
                        }
                    }
                }
            }
            while let Some((n, from)) = recv(&net.status, &mut buf) {
                if let Some(s) = packets::parse_status(&buf[..n]) {
                    brain
                        .on_status(s, from, now)
                        .iter()
                        .for_each(|o| net.send(o));
                }
            }
            while let Some((n, from)) = recv(&net.beat, &mut buf) {
                if let Some(c) = packets::parse_command(&buf[..n]) {
                    if let packets::Command::Beat {
                        from: player,
                        bpm,
                        beat_in_bar,
                    } = c
                        && snet.as_ref().is_some_and(|s| s.session.is_master())
                        && brain.player_master().is_some_and(|p| p.number == player)
                    {
                        follow_beat(&*clock, bpm, beat_in_bar, latency_us);
                    }
                    brain
                        .on_command(c, from, now)
                        .iter()
                        .for_each(|o| net.send(o));
                }
            }
            let playing_now = vcdj::playing(&clock.sample(), cfg.always_play);
            brain
                .tick(now, playing_now)
                .iter()
                .for_each(|o| net.send(o));
            if let Some(sn) = snet.as_mut() {
                sn.poll(now);
                if std::mem::take(&mut sn.session.taken_back) {
                    log("clock taken back in Syndicate: holding DJ Link master again");
                    brain.retake_master(now).iter().for_each(|o| net.send(o));
                }
                let player = brain.player_master().map(|p| p.status.and_then(|s| s.bpm));
                sn.session.want_master = player.is_some();
                if sn.session.is_master()
                    && let Some(Some(bpm)) = player
                    && (clock.sample().tempo - bpm).abs() > 0.005
                    && (20.0..=999.0).contains(&bpm)
                {
                    clock.set_tempo(bpm);
                }
                let s = clock.sample();
                let beat = s.beat.rem_euclid(65_536.0);
                sn.tick(
                    now,
                    crate::snet::packets::Timeline {
                        generation: 1,
                        beat,
                        link_beat: beat,
                        bpm: s.tempo.clamp(0.0, 999.0),
                        ratio: 1.0,
                    },
                );
                for e in sn.session.events.drain(..) {
                    log(&format!("Syndicate NET: {e}"));
                }
            }
            for e in brain.events.drain(..) {
                log(&e);
            }
            if last_master != Some(brain.master) {
                log(if brain.master {
                    "now TEMPO MASTER"
                } else {
                    "not tempo master"
                });
                last_master = Some(brain.master);
            }
            if now >= next_keepalive {
                let peers = (brain.peers.len() + 1).min(255) as u8;
                net.send(&Outgoing {
                    to: bcast(packets::ANNOUNCE_PORT),
                    bytes: packets::keepalive(&id, peers),
                });
                next_keepalive = now + vcdj::KEEPALIVE_INTERVAL;
            }
            if now >= next_status {
                let sample = clock.sample();
                let playing = vcdj::playing(&sample, cfg.always_play);
                let bytes = brain.status_packet(&sample, playing);
                for to in brain.status_targets() {
                    net.send(&Outgoing {
                        to,
                        bytes: bytes.clone(),
                    });
                }
                if let Some(snap) = &snapshot {
                    let mut s = snap.lock().unwrap();
                    s.master = brain.master;
                    s.syndicate_net = match snet.as_ref().map(|n| n.session.role) {
                        None => "off".into(),
                        Some(crate::snet::session::Role::Master) => "synctl leads".into(),
                        Some(crate::snet::session::Role::Requesting) => "requesting".into(),
                        Some(crate::snet::session::Role::Follower) => "Syndicate leads".into(),
                    };
                    s.tempo = sample.tempo;
                    s.link_peers = sample.peers;
                    let mut players: Vec<_> = brain.peers.values().collect();
                    players.sort_by_key(|p| p.number);
                    s.players = players
                        .iter()
                        .map(|p| {
                            let st = p.status;
                            format!(
                                "{} {}{}{}",
                                p.number,
                                p.name,
                                if st.is_some_and(|s| s.master) {
                                    " MASTER"
                                } else {
                                    ""
                                },
                                if st.is_some_and(|s| s.synced) {
                                    " SYNC"
                                } else {
                                    ""
                                }
                            )
                        })
                        .collect();
                }
                next_status = now + vcdj::STATUS_INTERVAL;
            }
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    })();
    beat_running.store(false, Ordering::Relaxed);
    let _ = beat_thread.join();
    if let Some(sn) = snet.as_mut() {
        sn.poll(Instant::now());
        sn.release();
        for e in sn.session.events.drain(..) {
            log(&format!("Syndicate NET: {e}"));
        }
    }
    result
}

/// While synctl leads Syndicate NET: pull Link tempo and phase onto the master player's beat.
fn follow_beat(clock: &dyn Clock, bpm: f64, beat_in_bar: u8, latency_us: i64) {
    if (20.0..=999.0).contains(&bpm) && (clock.sample().tempo - bpm).abs() > 0.005 {
        clock.set_tempo(bpm);
    }
    // The beat was heard about `latency_us` before the packet arrived (same knob as master mode).
    let s = clock.sample();
    let at = s.micros - latency_us;
    let beat_then = s.beat - (latency_us as f64 / 1e6) * s.tempo / 60.0;
    let tolerance = 0.002 * s.tempo / 60.0; // 2 ms
    if let Some(target) = clock::phase_target(beat_then, beat_in_bar, tolerance) {
        clock.force_beat_at(target, at);
    }
}

fn beat_loop(
    clock: &dyn Clock,
    id: &Identity,
    sock: &UdpSocket,
    to: SocketAddrV4,
    always_play: bool,
    latency_ms: f64,
    running: &AtomicBool,
) {
    let offset_us = (latency_ms * 1000.0).round() as i64;
    let trace = std::env::var_os("SYNCTL_DJLINK_TRACE").is_some();
    while running.load(Ordering::Relaxed) {
        let s = clock.sample();
        if !vcdj::playing(&s, always_play) {
            thread::sleep(Duration::from_millis(50));
            continue;
        }
        // Next whole beat on the Link timeline, shifted by the latency offset.
        let mut next = s.beat.floor() + 1.0;
        let mut target = clock.time_at_beat(next) + offset_us;
        while target <= clock.now_micros() + 500 {
            next += 1.0;
            target = clock.time_at_beat(next) + offset_us;
        }
        // Coarse sleep, then spin the last few ms on the Link clock (macOS sleeps overshoot).
        loop {
            if !running.load(Ordering::Relaxed) {
                return;
            }
            let left = target - clock.now_micros();
            if left <= 0 {
                break;
            }
            if left > 6_000 {
                thread::sleep(Duration::from_micros((left - 5_000) as u64));
                // Tempo may have changed while sleeping: re-aim at the same beat.
                target = clock.time_at_beat(next) + offset_us;
            } else {
                std::hint::spin_loop();
            }
        }
        let late_us = clock.now_micros() - target;
        let tempo = clock.sample().tempo;
        let in_bar = (next.rem_euclid(4.0) as u8) + 1;
        let _ = sock.send_to(&packets::beat(id, tempo, in_bar), to);
        if trace {
            eprintln!(
                "djlink: beat {in_bar} sent {:+.3} ms after the Link beat",
                late_us as f64 / 1000.0
            );
        }
    }
}

/// `synctl djlink`: run the virtual player in the foreground, printing a status line each second.
pub fn run_foreground(cfg: &DjLinkConfig, seconds: u64, running: &Arc<AtomicBool>) -> Result<()> {
    let snapshot = Arc::new(Mutex::new(Snapshot::default()));
    let (flag, snap) = (running.clone(), snapshot.clone());
    let printer = thread::spawn(move || {
        while flag.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(1));
            let s = snap.lock().unwrap().clone();
            eprintln!(
                "djlink: {} | Syndicate NET: {} | Link {:.2} BPM, {} peer(s) | players: {}",
                if s.master { "MASTER" } else { "follower" },
                s.syndicate_net,
                s.tempo,
                s.link_peers,
                if s.players.is_empty() {
                    "none".into()
                } else {
                    s.players.join(", ")
                }
            );
        }
    });
    let stop = running.clone();
    if seconds > 0 {
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(seconds));
            stop.store(false, Ordering::Relaxed);
        });
    }
    let result = run(cfg, running, Some(snapshot));
    running.store(false, Ordering::Relaxed);
    let _ = printer.join();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_and_validation() {
        let c = DjLinkConfig::default();
        assert!(c.validate().is_ok());
        assert_eq!(c.player_number, 3);
        for bad in [0u8, 5, 33] {
            let c = DjLinkConfig {
                player_number: bad,
                ..DjLinkConfig::default()
            };
            assert!(c.validate().is_err());
        }
        let c = DjLinkConfig {
            interface: "nope".into(),
            ..DjLinkConfig::default()
        };
        assert!(c.validate().is_err());
    }
}
