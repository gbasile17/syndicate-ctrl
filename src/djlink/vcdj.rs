//! Virtual DJ Link player whose tempo and beat come from the musical clock (Ableton Link).
//!
//! `Brain` holds the protocol decisions (device table, tempo master handoff) and is driven by
//! parsed packets and ticks; it returns packets to send. `run` owns the sockets and timing.
use super::{
    clock::Sample,
    packets::{self, Announce, Command, Identity, OurStatus, PeerStatus},
};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddrV4},
    time::{Duration, Instant},
};

pub const STATUS_INTERVAL: Duration = Duration::from_millis(200);
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_millis(1500);
const PEER_TIMEOUT: Duration = Duration::from_secs(10);
const MASTER_RETRY: Duration = Duration::from_secs(2);
const STATUS_STALE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub to: SocketAddrV4,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub number: u8,
    pub name: String,
    pub ip: Ipv4Addr,
    pub last_seen: Instant,
    pub status: Option<PeerStatus>,
    /// When the last status packet arrived (a master that stops reporting is no longer master).
    pub status_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fatal {
    /// Another device owns our player number.
    NumberInUse(u8),
}

pub struct Brain {
    pub id: Identity,
    /// Take the master role whenever no other device holds it (and at start-up).
    pub take_master: bool,
    pub peers: HashMap<u8, Peer>,
    pub master: bool,
    pub synced: bool,
    requesting_from: u8,
    yielded_from: u8,
    yielding_to: u8,
    sync_counter: u32,
    largest_sync: u32,
    packet_counter: u32,
    last_master_try: Option<Instant>,
    /// Set after we yield to a DJ's choice; cleared once nobody is master any more.
    deferring: bool,
    /// Players to switch into BEAT SYNC when they appear (once per appearance).
    pub sync_players: Vec<u8>,
    sync_sent: std::collections::HashSet<u8>,
    pub events: Vec<String>,
}

impl Brain {
    pub fn new(id: Identity, take_master: bool) -> Self {
        Self {
            id,
            take_master,
            peers: HashMap::new(),
            master: false,
            synced: true,
            requesting_from: 0,
            yielded_from: 0,
            yielding_to: 0xff,
            sync_counter: 1,
            largest_sync: 1,
            packet_counter: 0,
            last_master_try: None,
            deferring: false,
            sync_players: Vec::new(),
            sync_sent: std::collections::HashSet::new(),
            events: Vec::new(),
        }
    }

    fn log(&mut self, message: String) {
        self.events.push(message);
    }

    fn ip(&self) -> Ipv4Addr {
        Ipv4Addr::from(self.id.ip)
    }

    /// The device currently reporting itself as master (other than us).
    pub fn current_master(&self) -> Option<&Peer> {
        self.peers.values().find(|p| {
            p.status.is_some_and(|s| s.master)
                && p.number != self.id.number
                && p.status_at.is_some_and(|t| t.elapsed() < STATUS_STALE)
        })
    }

    pub fn on_announce(
        &mut self,
        a: &Announce,
        from: Ipv4Addr,
        now: Instant,
    ) -> Result<Vec<Outgoing>, Fatal> {
        if from == self.ip() {
            return Ok(vec![]); // our own broadcast
        }
        let mut out = vec![];
        match a.kind {
            packets::T_KEEPALIVE => {
                if a.number == self.id.number {
                    return Err(Fatal::NumberInUse(a.number));
                }
                let peer = self.peers.entry(a.number).or_insert_with(|| Peer {
                    number: a.number,
                    name: a.name.clone(),
                    ip: from,
                    last_seen: now,
                    status: None,
                    status_at: None,
                });
                peer.name = a.name.clone();
                peer.ip = from;
                peer.last_seen = now;
            }
            packets::T_CLAIM2 | packets::T_CLAIM3 if a.number == self.id.number => {
                self.events.push(format!(
                    "{} tried to claim our player number; defending",
                    a.name
                ));
                out.push(Outgoing {
                    to: SocketAddrV4::new(from, packets::ANNOUNCE_PORT),
                    bytes: packets::defense(&self.id),
                });
            }
            packets::T_DEFENSE if a.number == self.id.number => {
                return Err(Fatal::NumberInUse(a.number));
            }
            _ => {}
        }
        Ok(out)
    }

    pub fn on_status(&mut self, s: PeerStatus, from: Ipv4Addr, now: Instant) -> Vec<Outgoing> {
        let mut out = vec![];
        if s.number == self.id.number {
            return out;
        }
        if !s.is_mixer
            && self.sync_players.contains(&s.number)
            && !self.sync_sent.contains(&s.number)
        {
            self.sync_sent.insert(s.number);
            if !s.synced {
                self.log(format!("switching player {} to BEAT SYNC", s.number));
                out.push(Outgoing {
                    to: SocketAddrV4::new(from, packets::BEAT_PORT),
                    bytes: packets::sync_control(&self.id, 0x10),
                });
            }
        }
        if let Some(n) = s.sync_counter {
            self.largest_sync = self.largest_sync.max(n);
        }
        let peer = self.peers.entry(s.number).or_insert_with(|| Peer {
            number: s.number,
            name: String::new(),
            ip: from,
            last_seen: now,
            status: None,
            status_at: None,
        });
        peer.ip = from;
        peer.last_seen = now;
        peer.status = Some(s);
        peer.status_at = Some(now);

        if s.master {
            match s.yielding_to {
                None => {
                    // Normal master packet: someone else holds the role.
                    if self.master {
                        if self.yielding_to == s.number {
                            self.sync_counter = self.largest_sync + 1;
                            self.log(format!("handed master to player {}", s.number));
                        } else {
                            self.log(format!(
                                "player {} asserted master while we held it",
                                s.number
                            ));
                        }
                        self.master = false;
                        self.deferring = true;
                    }
                    self.yielding_to = 0xff;
                }
                Some(to) if to == self.id.number => {
                    // The master is handing over to us (requested, or unsolicited while it is stopped).
                    if !self.master {
                        self.master = true;
                        self.requesting_from = 0;
                        self.yielded_from = 0;
                        self.deferring = false;
                        self.log(format!("took master from player {}", s.number));
                    }
                }
                Some(_) => {}
            }
        }
        out
    }

    pub fn on_command(&mut self, c: Command, from: Ipv4Addr, now: Instant) -> Vec<Outgoing> {
        let mut out = vec![];
        match c {
            Command::MasterRequest { from: n } if n != self.id.number => {
                if self.master {
                    // Respect the DJ: hand the role over and announce it in our status.
                    self.yielding_to = n;
                    self.log(format!("player {n} asked for master; yielding"));
                    out.push(Outgoing {
                        to: SocketAddrV4::new(from, packets::BEAT_PORT),
                        bytes: packets::master_response(&self.id),
                    });
                }
            }
            Command::MasterResponse { from: n, yielded } => {
                if yielded && n == self.requesting_from {
                    self.yielded_from = n;
                    self.requesting_from = 0;
                    self.log(format!("player {n} agreed to yield master"));
                }
            }
            Command::SyncControl { command: 0x01, .. } => {
                self.deferring = false;
                out.extend(self.become_master(now, true));
            }
            Command::SyncControl { command: 0x10, .. } => self.synced = true,
            Command::SyncControl { command: 0x20, .. } => self.synced = false,
            _ => {}
        }
        out
    }

    /// The real player currently holding tempo master (not a mixer, not us).
    pub fn player_master(&self) -> Option<&Peer> {
        self.current_master()
            .filter(|p| p.status.is_some_and(|s| !s.is_mixer))
    }

    /// The DJ took the clock back in Syndicate: hold DJ Link master again so players follow it.
    pub fn retake_master(&mut self, now: Instant) -> Vec<Outgoing> {
        self.deferring = false;
        self.become_master(now, true)
    }

    /// Start taking the master role: ask the current master, or assert it if there is none.
    pub fn become_master(&mut self, now: Instant, force: bool) -> Vec<Outgoing> {
        if self.master {
            return vec![];
        }
        if !force
            && self
                .last_master_try
                .is_some_and(|t| now.duration_since(t) < MASTER_RETRY)
        {
            return vec![];
        }
        self.last_master_try = Some(now);
        if let Some(m) = self.current_master() {
            let (n, ip) = (m.number, m.ip);
            self.requesting_from = n;
            self.log(format!("asking player {n} for master"));
            vec![Outgoing {
                to: SocketAddrV4::new(ip, packets::BEAT_PORT),
                bytes: packets::master_request(&self.id),
            }]
        } else {
            self.master = true;
            self.requesting_from = 0;
            self.log("became master (no other master)".into());
            vec![]
        }
    }

    /// Housekeeping: expire silent devices and claim master when appropriate. `playing` is false
    /// when the clock has no source (Syndicate not in the Link session): then we never hold master.
    pub fn tick(&mut self, now: Instant, playing: bool) -> Vec<Outgoing> {
        let expired: Vec<u8> = self
            .peers
            .values()
            .filter(|p| now.duration_since(p.last_seen) > PEER_TIMEOUT)
            .map(|p| p.number)
            .collect();
        for n in expired {
            self.peers.remove(&n);
            self.sync_sent.remove(&n);
            self.log(format!("player {n} left the network"));
        }
        if self.current_master().is_none() {
            self.deferring = false;
        }
        if !playing {
            if self.master {
                self.master = false;
                self.yielding_to = 0xff;
                self.log("no Link clock (Syndicate gone?); releasing master".into());
            }
            return vec![];
        }
        if self.take_master && !self.master && !self.deferring {
            return self.become_master(now, false);
        }
        vec![]
    }

    pub fn status_packet(&mut self, sample: &Sample, playing: bool) -> Vec<u8> {
        self.packet_counter = self.packet_counter.wrapping_add(1);
        packets::cdj_status(
            &self.id,
            &OurStatus {
                playing,
                master: self.master,
                synced: self.synced,
                on_air: false,
                bpm: sample.tempo,
                beat: if playing { sample.beat_number() } else { 0 },
                beat_in_bar: sample.beat_in_bar(),
                sync_counter: self.sync_counter,
                yielding_to: self.yielding_to,
                packet_counter: self.packet_counter,
            },
        )
    }

    pub fn status_targets(&self) -> Vec<SocketAddrV4> {
        self.peers
            .values()
            .map(|p| SocketAddrV4::new(p.ip, packets::STATUS_PORT))
            .collect()
    }
}

/// Clock-driven decisions shared by the status and beat senders.
pub fn playing(sample: &Sample, always_play: bool) -> bool {
    always_play || sample.peers > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brain() -> Brain {
        Brain::new(
            Identity {
                name: "Syndicate".into(),
                number: 3,
                mac: [0; 6],
                ip: [169, 254, 1, 3],
            },
            true,
        )
    }
    fn ip(n: u8) -> Ipv4Addr {
        Ipv4Addr::new(169, 254, 1, n)
    }
    fn keepalive(n: u8) -> Announce {
        Announce {
            kind: packets::T_KEEPALIVE,
            name: format!("XDJ-{n}"),
            number: n,
            ip: [169, 254, 1, n],
        }
    }
    fn status(n: u8, master: bool, yielding_to: Option<u8>) -> PeerStatus {
        PeerStatus {
            number: n,
            is_mixer: false,
            playing: true,
            master,
            synced: true,
            yielding_to,
            sync_counter: Some(5),
            bpm: Some(128.0),
        }
    }

    #[test]
    fn becomes_master_when_nobody_is() {
        let mut b = brain();
        let now = Instant::now();
        b.on_announce(&keepalive(1), ip(1), now).unwrap();
        b.on_status(status(1, false, None), ip(1), now);
        assert!(b.tick(now, true).is_empty());
        assert!(b.master);
    }

    #[test]
    fn full_handoff_from_a_player() {
        let mut b = brain();
        let now = Instant::now();
        b.on_announce(&keepalive(2), ip(2), now).unwrap();
        b.on_status(status(2, true, None), ip(2), now);
        let out = b.tick(now, true);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].to, SocketAddrV4::new(ip(2), 50001));
        assert_eq!(out[0].bytes[0x0a], packets::T_MASTER_REQUEST);
        assert!(!b.master);
        b.on_command(
            Command::MasterResponse {
                from: 2,
                yielded: true,
            },
            ip(2),
            now,
        );
        assert!(!b.master, "wait for Mh in its status");
        b.on_status(status(2, true, Some(3)), ip(2), now);
        assert!(b.master);
    }

    #[test]
    fn yields_to_a_dj_and_does_not_fight_back() {
        let mut b = brain();
        let now = Instant::now();
        b.on_announce(&keepalive(1), ip(1), now).unwrap();
        b.tick(now, true);
        assert!(b.master);
        let out = b.on_command(Command::MasterRequest { from: 1 }, ip(1), now);
        assert_eq!(out[0].bytes[0x0a], packets::T_MASTER_RESPONSE);
        let s = b.status_packet(
            &Sample {
                micros: 0,
                tempo: 124.0,
                beat: 0.0,
                peers: 1,
            },
            true,
        );
        assert_eq!(s[0x9f], 1, "Mh announces the new master");
        b.on_status(status(1, true, None), ip(1), now);
        assert!(!b.master);
        assert!(
            b.tick(now + Duration::from_secs(5), true).is_empty(),
            "no retake while a DJ holds master"
        );
        let s = b.status_packet(
            &Sample {
                micros: 0,
                tempo: 124.0,
                beat: 0.0,
                peers: 1,
            },
            true,
        );
        assert_eq!(s[0x9f], 0xff);
        assert_eq!(
            packets::be(&s, 0x84, 4),
            6,
            "sync counter = largest seen + 1"
        );
        // The player releases master: we take it again.
        b.on_status(status(1, false, None), ip(1), now + Duration::from_secs(6));
        b.tick(now + Duration::from_secs(6), true);
        assert!(b.master);
    }

    #[test]
    fn mixer_become_master_command_retakes() {
        let mut b = brain();
        let now = Instant::now();
        b.on_announce(&keepalive(1), ip(1), now).unwrap();
        b.on_status(status(1, true, None), ip(1), now);
        b.deferring = true;
        assert!(b.tick(now, true).is_empty());
        let out = b.on_command(
            Command::SyncControl {
                from: 33,
                command: 0x01,
            },
            ip(33),
            now,
        );
        assert_eq!(out[0].bytes[0x0a], packets::T_MASTER_REQUEST);
    }

    #[test]
    fn releases_master_without_a_clock_source() {
        let mut b = brain();
        let now = Instant::now();
        assert!(b.tick(now, false).is_empty());
        assert!(!b.master, "never claims master without Syndicate");
        b.tick(now, true);
        assert!(b.master);
        b.tick(now, false);
        assert!(!b.master);
    }

    #[test]
    fn number_conflicts() {
        let mut b = brain();
        let now = Instant::now();
        assert_eq!(
            b.on_announce(&keepalive(3), ip(9), now),
            Err(Fatal::NumberInUse(3))
        );
        let claim = Announce {
            kind: packets::T_CLAIM3,
            name: "CDJ".into(),
            number: 3,
            ip: [0; 4],
        };
        let out = b.on_announce(&claim, ip(9), now).unwrap();
        assert_eq!(out[0].bytes[0x0a], packets::T_DEFENSE);
    }

    #[test]
    fn listed_players_are_switched_to_sync_once() {
        let mut b = brain();
        b.sync_players = vec![1];
        let now = Instant::now();
        let mut s = status(1, false, None);
        s.synced = false;
        let out = b.on_status(s, ip(1), now);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].bytes[0x0a], packets::T_SYNC_CONTROL);
        assert_eq!(out[0].bytes[0x2b], 0x10);
        assert!(b.on_status(s, ip(1), now).is_empty());
        assert!(b.on_status(status(2, false, None), ip(2), now).is_empty());
    }

    #[test]
    fn silent_players_expire() {
        let mut b = brain();
        let now = Instant::now();
        b.on_announce(&keepalive(1), ip(1), now).unwrap();
        b.tick(now + Duration::from_secs(11), true);
        assert!(b.peers.is_empty());
    }
}
