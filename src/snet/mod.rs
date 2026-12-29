//! Syndicate NET (Syndicate's own multi-machine clock election), reverse-engineered from
//! Syndicate 1.1.10. See docs/syndicate-net-notes.md.
//!
//! synctl joins as an extra "Syndicate machine". When a DJ Link player is tempo master, synctl asks
//! Syndicate for the network clock; Syndicate then shows FOLLOW and follows Ableton Link, which
//! synctl drives from the player. The role is handed back when the player gives up master, when the
//! DJ takes the clock back in Syndicate, and on exit.
pub mod packets;
pub mod session;

use anyhow::{Context, Result};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    time::Instant,
};

pub use session::Session;

pub struct Snet {
    sock: UdpSocket,
    group: SocketAddrV4,
    pub session: Session,
}

/// A stable-per-run instance id: 32 lowercase hex characters, like Syndicate's.
fn instance_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for salt in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        h.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

impl Snet {
    /// Bind UDP 20871 (shared with Syndicate), join 239.255.71.71 on every IPv4 interface and send
    /// through `send_if`.
    pub fn open(send_if: Ipv4Addr, name: &str) -> Result<Self> {
        let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        s.set_reuse_address(true)?;
        #[cfg(unix)]
        s.set_reuse_port(true)?;
        s.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, packets::PORT).into())
            .context("cannot bind Syndicate NET port 20871")?;
        let group = Ipv4Addr::from(packets::GROUP);
        let mut joined = 0;
        for i in if_addrs::get_if_addrs().unwrap_or_default() {
            if let if_addrs::IfAddr::V4(v4) = &i.addr
                && s.join_multicast_v4(&group, &v4.ip).is_ok()
            {
                joined += 1;
            }
        }
        anyhow::ensure!(
            joined > 0,
            "could not join the Syndicate NET multicast group (macOS Local Network permission?)"
        );
        s.set_multicast_if_v4(&send_if)?;
        s.set_multicast_ttl_v4(1)?;
        s.set_multicast_loop_v4(true)?;
        let sock: UdpSocket = s.into();
        sock.set_nonblocking(true)?;
        Ok(Self {
            sock,
            group: SocketAddrV4::new(group, packets::PORT),
            session: Session::new(instance_id(), format!("{name} @ DJ Link")),
        })
    }

    pub fn send(&self, messages: &[packets::Message]) {
        for m in messages {
            if let Err(e) = self.sock.send_to(&packets::encode(m), self.group)
                && e.kind() != ErrorKind::WouldBlock
            {
                eprintln!("syndicate-net: send failed: {e}");
            }
        }
    }

    /// Read everything pending and let the session react.
    pub fn poll(&mut self, now: Instant) {
        let mut buf = [0u8; 512];
        while let Ok((n, _)) = self.sock.recv_from(&mut buf) {
            if let Some(m) = packets::decode(&buf[..n]) {
                let out = self.session.on_message(&m, now);
                self.send(&out);
            }
        }
    }

    pub fn tick(&mut self, now: Instant, timeline: packets::Timeline) {
        let out = self.session.tick(now, timeline);
        self.send(&out);
    }

    /// Hand the clock back to Syndicate (call on exit).
    pub fn release(&mut self) {
        let out = self.session.release();
        for _ in 0..3 {
            self.send(&out);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn instance_ids_look_like_syndicates() {
        let id = super::instance_id();
        assert_eq!(id.len(), 32);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(id, super::instance_id());
    }
}
