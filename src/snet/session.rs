//! Syndicate NET master election, from synctl's point of view.
//!
//! synctl takes the role only while asked to (`want_master`, i.e. while a DJ Link player is tempo
//! master) and hands it back to Syndicate otherwise, on request, and on exit. While synctl holds the
//! role, Syndicate shows FOLLOW and follows Ableton Link, which synctl drives.
use super::packets::{Message, Timeline, kind};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(500);
pub const TIMELINE_INTERVAL: Duration = Duration::from_millis(50);
const PEER_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_RETRY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Follower,
    Requesting,
    Master,
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub name: String,
    pub last_seen: Instant,
    pub master: String,
}

pub struct Session {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub want_master: bool,
    pub term: u64,
    /// Current master id as reported by the network ("" = none known).
    pub master: String,
    pub peers: HashMap<String, Peer>,
    seq: u64,
    last_request: Option<Instant>,
    next_heartbeat: Option<Instant>,
    next_timeline: Option<Instant>,
    /// Set when a Syndicate instance asked us for the role (the DJ pressed MASTER in Syndicate).
    pub taken_back: bool,
    pub events: Vec<String>,
}

impl Session {
    pub fn new(id: String, name: String) -> Self {
        Self {
            id,
            name,
            role: Role::Follower,
            want_master: false,
            term: 0,
            master: String::new(),
            peers: HashMap::new(),
            seq: 0,
            last_request: None,
            next_heartbeat: None,
            next_timeline: None,
            taken_back: false,
            events: Vec::new(),
        }
    }

    pub fn is_master(&self) -> bool {
        self.role == Role::Master
    }

    fn msg(&mut self, kind: u8, term: u64, master: &str, arg: &str) -> Message {
        self.seq += 1;
        let status = kind == kind::STATUS;
        Message {
            kind,
            seq: self.seq,
            term,
            sender: self.id.clone(),
            master: master.into(),
            arg: arg.into(),
            name: self.name.clone(),
            // Status as one deck numbered far above Syndicate's (Syndicate validates 1–4 decks and
            // first deck + count <= 261), so we do not take deck numbers it uses.
            b: if status { [0, 0, 0, 0, 1] } else { [0; 5] },
            u16: if status { 200 } else { 0 },
            q: if status { 9 } else { 0 },
            timeline: None,
        }
    }

    /// The Syndicate instance to hand the role to: the master we took it from, else any peer.
    fn syndicate(&self) -> Option<String> {
        self.peers
            .iter()
            .max_by_key(|(_, p)| p.last_seen)
            .map(|(id, _)| id.clone())
    }

    fn master_alive(&self, now: Instant) -> bool {
        self.master == self.id
            || self
                .peers
                .get(&self.master)
                .is_some_and(|p| now.duration_since(p.last_seen) < PEER_TIMEOUT)
    }

    pub fn on_message(&mut self, m: &Message, now: Instant) -> Vec<Message> {
        if m.sender == self.id || m.sender.is_empty() {
            return vec![];
        }
        let mut out = vec![];
        let peer = self.peers.entry(m.sender.clone()).or_insert_with(|| Peer {
            name: m.name.clone(),
            last_seen: now,
            master: String::new(),
        });
        peer.name = m.name.clone();
        peer.last_seen = now;
        if !m.master.is_empty() {
            peer.master = m.master.clone();
        }
        let newer = m.term > self.term;
        self.term = self.term.max(m.term);
        match m.kind {
            kind::GRANT if m.master == self.id && m.arg == self.id => {
                if self.role != Role::Master {
                    self.role = Role::Master;
                    self.events.push(format!(
                        "Syndicate NET master granted by {} (term {})",
                        m.name, m.term
                    ));
                }
                self.master = self.id.clone();
                self.next_heartbeat = Some(now);
                self.next_timeline = Some(now);
            }
            kind::REQUEST if m.master == self.id && self.role == Role::Master => {
                // The DJ took the clock back in Syndicate: hand it over at once.
                out.push(self.grant_to(&m.sender.clone(), &m.name.clone()));
                self.taken_back = true;
            }
            kind::GRANT | kind::CLAIM | kind::HEARTBEAT | kind::STATUS | kind::TIMELINE
                if !m.master.is_empty()
                    && m.master != self.id
                    && (newer || m.kind == kind::GRANT || self.role != Role::Master) =>
            {
                if self.role == Role::Master {
                    self.events
                        .push(format!("lost Syndicate NET master to {}", m.name));
                    self.role = Role::Follower;
                }
                self.master = m.master.clone();
            }
            _ => {}
        }
        out
    }

    fn grant_to(&mut self, id: &str, name: &str) -> Message {
        self.term += 1;
        let (term, id) = (self.term, id.to_string());
        self.role = Role::Follower;
        self.master = id.clone();
        self.events.push(format!(
            "handed Syndicate NET master to {name} (term {term})"
        ));
        self.msg(kind::GRANT, term, &id, &id)
    }

    /// Periodic work. `timeline` is the Link-based timeline to publish while we are master.
    pub fn tick(&mut self, now: Instant, timeline: Timeline) -> Vec<Message> {
        self.peers
            .retain(|_, p| now.duration_since(p.last_seen) < PEER_TIMEOUT);
        let mut out = vec![];
        match (self.want_master, self.role) {
            (true, Role::Follower | Role::Requesting) => {
                let due = self
                    .last_request
                    .is_none_or(|t| now.duration_since(t) >= REQUEST_RETRY);
                if due {
                    self.last_request = Some(now);
                    if self.master_alive(now) && self.master != self.id {
                        let m = self.master.clone();
                        self.role = Role::Requesting;
                        out.push(self.msg(kind::REQUEST, self.term, &m, &m));
                    } else if !self.peers.is_empty() {
                        // Nobody holds the clock: claim it with a new term (as Syndicate does).
                        self.term += 1;
                        let (term, id) = (self.term, self.id.clone());
                        out.push(self.msg(kind::CLAIM, term, &id, ""));
                        self.role = Role::Master;
                        self.master = id;
                        self.events
                            .push(format!("claimed Syndicate NET master (term {term})"));
                    }
                }
            }
            (false, Role::Master) => out.extend(self.release()),
            (false, Role::Requesting) => self.role = Role::Follower,
            _ => {}
        }
        if self.role == Role::Master {
            let id = self.id.clone();
            if self.next_heartbeat.is_none_or(|t| now >= t) {
                for k in [kind::DECK_SERVICE, kind::HEARTBEAT, kind::STATUS] {
                    out.push(self.msg(k, self.term, &id, ""));
                }
                self.next_heartbeat = Some(now + HEARTBEAT_INTERVAL);
            }
            if self.next_timeline.is_none_or(|t| now >= t) {
                let mut m = self.msg(kind::TIMELINE, self.term, &id, "");
                m.timeline = Some(timeline);
                out.push(m);
                self.next_timeline = Some(now + TIMELINE_INTERVAL);
            }
        }
        out
    }

    /// Give the role back to Syndicate (when no longer wanted, and on exit).
    pub fn release(&mut self) -> Vec<Message> {
        if self.role != Role::Master {
            self.role = Role::Follower;
            return vec![];
        }
        match self.syndicate() {
            Some(id) => {
                let name = self.peers[&id].name.clone();
                vec![self.grant_to(&id, &name)]
            }
            None => {
                self.role = Role::Follower;
                self.master.clear();
                vec![]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYN: &str = "1fff5c80a99e4cd291e20c110ffde590";
    const US: &str = "5ca1ab1e00004000800000000000d71c";

    fn tl() -> Timeline {
        Timeline {
            generation: 1,
            beat: 10.0,
            link_beat: 10.0,
            bpm: 124.0,
            ratio: 1.0,
        }
    }
    fn from_syndicate(kind: u8, term: u64, master: &str, arg: &str) -> Message {
        Message {
            kind,
            seq: 1,
            term,
            sender: SYN.into(),
            master: master.into(),
            arg: arg.into(),
            name: "Syndicate @ Mac".into(),
            b: [0; 5],
            u16: 0,
            q: 0,
            timeline: None,
        }
    }
    fn session() -> Session {
        Session::new(US.into(), "synctl @ DJ Link".into())
    }

    #[test]
    fn requests_grant_then_publishes_heartbeats_and_timeline() {
        let mut s = session();
        let now = Instant::now();
        s.on_message(&from_syndicate(kind::HEARTBEAT, 5, SYN, ""), now);
        assert!(s.tick(now, tl()).is_empty(), "nothing while not wanted");
        s.want_master = true;
        let out = s.tick(now, tl());
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].kind, out[0].term), (kind::REQUEST, 5));
        assert_eq!((out[0].master.as_str(), out[0].arg.as_str()), (SYN, SYN));
        assert!(
            s.tick(now + Duration::from_millis(100), tl()).is_empty(),
            "retry is rate limited"
        );
        s.on_message(&from_syndicate(kind::GRANT, 6, US, US), now);
        assert!(s.is_master());
        let out = s.tick(now, tl());
        let kinds: Vec<u8> = out.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            vec![
                kind::DECK_SERVICE,
                kind::HEARTBEAT,
                kind::STATUS,
                kind::TIMELINE
            ]
        );
        assert!(out.iter().all(|m| m.term == 6 && m.master == US));
        assert_eq!(out[3].timeline, Some(tl()));
        let out = s.tick(now + Duration::from_millis(60), tl());
        assert_eq!(
            out.iter().map(|m| m.kind).collect::<Vec<_>>(),
            vec![kind::TIMELINE]
        );
    }

    #[test]
    fn hands_back_when_not_wanted_with_a_newer_term() {
        let mut s = session();
        let now = Instant::now();
        s.on_message(&from_syndicate(kind::HEARTBEAT, 5, SYN, ""), now);
        s.want_master = true;
        s.tick(now, tl());
        s.on_message(&from_syndicate(kind::GRANT, 6, US, US), now);
        s.want_master = false;
        let out = s.tick(now, tl());
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].kind, out[0].term), (kind::GRANT, 7));
        assert_eq!((out[0].master.as_str(), out[0].arg.as_str()), (SYN, SYN));
        assert!(!s.is_master());
    }

    #[test]
    fn syndicate_taking_the_clock_back_is_granted_immediately() {
        let mut s = session();
        let now = Instant::now();
        s.on_message(&from_syndicate(kind::HEARTBEAT, 5, SYN, ""), now);
        s.want_master = true;
        s.tick(now, tl());
        s.on_message(&from_syndicate(kind::GRANT, 6, US, US), now);
        let out = s.on_message(&from_syndicate(kind::REQUEST, 6, US, US), now);
        assert_eq!(
            (out[0].kind, out[0].term, out[0].master.as_str()),
            (kind::GRANT, 7, SYN)
        );
        assert!(s.taken_back && !s.is_master());
    }

    #[test]
    fn release_on_exit_and_without_peers() {
        let mut s = session();
        assert!(s.release().is_empty());
        let now = Instant::now();
        s.on_message(&from_syndicate(kind::HEARTBEAT, 5, SYN, ""), now);
        s.want_master = true;
        s.tick(now, tl());
        s.on_message(&from_syndicate(kind::GRANT, 6, US, US), now);
        let out = s.release();
        assert_eq!(out[0].kind, kind::GRANT);
    }

    #[test]
    fn claims_when_nobody_holds_the_clock() {
        let mut s = session();
        let now = Instant::now();
        // Syndicate is present but reports no master.
        s.on_message(&from_syndicate(kind::HEARTBEAT, 3, "", ""), now);
        s.want_master = true;
        let out = s.tick(now, tl());
        assert_eq!((out[0].kind, out[0].term), (kind::CLAIM, 4));
        assert!(s.is_master());
    }

    #[test]
    fn a_newer_master_elsewhere_ends_our_role() {
        let mut s = session();
        let now = Instant::now();
        s.on_message(&from_syndicate(kind::HEARTBEAT, 5, SYN, ""), now);
        s.want_master = true;
        s.tick(now, tl());
        s.on_message(&from_syndicate(kind::GRANT, 6, US, US), now);
        s.on_message(&from_syndicate(kind::HEARTBEAT, 7, SYN, ""), now);
        assert!(!s.is_master());
    }

    #[test]
    fn silent_syndicate_expires() {
        let mut s = session();
        let now = Instant::now();
        s.on_message(&from_syndicate(kind::HEARTBEAT, 5, SYN, ""), now);
        s.tick(now + Duration::from_secs(4), tl());
        assert!(s.peers.is_empty());
    }
}
