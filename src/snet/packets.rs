//! Syndicate NET sync messages (238 bytes, protocol version 6), as observed in Syndicate 1.1.10.
//! See docs/syndicate-net-notes.md for how the layout and rules were established.

pub const GROUP: [u8; 4] = [239, 255, 71, 71];
pub const PORT: u16 = 20871;
pub const LEN: usize = 238;
pub const MAGIC: [u8; 3] = *b"APN";
pub const VERSION: u8 = 6;

pub mod kind {
    pub const HEARTBEAT: u8 = 1;
    pub const REQUEST: u8 = 2;
    /// Sent by the master (or a leaving master) to grant the role: term+1, master = arg = new master.
    pub const GRANT: u8 = 3;
    pub const CLAIM: u8 = 4;
    pub const DECK_SERVICE: u8 = 5;
    /// Hand the role to a chosen target with a deck (seen in the code, not used by synctl).
    #[allow(dead_code)]
    pub const HANDOFF: u8 = 6;
    pub const STATUS: u8 = 7;
    pub const TIMELINE: u8 = 9;
}

/// Master timeline: Syndicate beat, Link beat, tempo (kind 9).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
    pub generation: u64,
    pub beat: f64,
    pub link_beat: f64,
    pub bpm: f64,
    pub ratio: f64,
}

impl Timeline {
    /// Syndicate's `TimelineReference::valid()`.
    pub fn valid(&self) -> bool {
        (1..(1u64 << 52)).contains(&self.generation)
            && self.beat.is_finite()
            && self.beat.abs() < 1e9
            && (0.0..65_536.0).contains(&self.link_beat)
            && (0.0..=999.0).contains(&self.bpm)
            && self.ratio.is_normal()
            && self.ratio > 0.0
            && self.ratio <= 1.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub kind: u8,
    pub seq: u64,
    pub term: u64,
    /// Instance ids are 32 lowercase hex characters (a UUID without dashes).
    pub sender: String,
    pub master: String,
    pub arg: String,
    pub name: String,
    /// Bytes 0xb7..0xbb (flags / deck fields; kind 7 carries [0, 0, 0, 0, 4]).
    pub b: [u8; 5],
    pub u16: u16,
    pub q: u64,
    /// Version-6 block. All zero (None) except on timelines.
    pub timeline: Option<Timeline>,
}

fn put_str(p: &mut [u8], at: usize, len: usize, s: &str) {
    let b = s.as_bytes();
    let n = b.len().min(len);
    p[at..at + n].copy_from_slice(&b[..n]);
}

fn get_str(p: &[u8], at: usize, len: usize) -> String {
    let raw = &p[at..at + len];
    let end = raw.iter().position(|&c| c == 0).unwrap_or(len);
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

fn u64_at(p: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(p[at..at + 8].try_into().unwrap())
}

fn f64_at(p: &[u8], at: usize) -> f64 {
    f64::from_bits(u64_at(p, at))
}

pub fn encode(m: &Message) -> [u8; LEN] {
    let mut p = [0u8; LEN];
    p[..3].copy_from_slice(&MAGIC);
    p[3] = VERSION;
    p[4] = m.kind;
    p[0x05..0x0d].copy_from_slice(&m.seq.to_be_bytes());
    p[0x0d..0x15].copy_from_slice(&m.term.to_be_bytes());
    put_str(&mut p, 0x15, 32, &m.sender);
    put_str(&mut p, 0x35, 32, &m.master);
    put_str(&mut p, 0x55, 32, &m.arg);
    put_str(&mut p, 0x75, 66, &m.name);
    p[0xb7..0xbc].copy_from_slice(&m.b);
    p[0xbc..0xbe].copy_from_slice(&m.u16.to_be_bytes());
    p[0xbe..0xc6].copy_from_slice(&m.q.to_be_bytes());
    if let Some(t) = m.timeline {
        p[0xc6..0xce].copy_from_slice(&t.generation.to_be_bytes());
        p[0xce..0xd6].copy_from_slice(&t.beat.to_bits().to_be_bytes());
        p[0xd6..0xde].copy_from_slice(&t.link_beat.to_bits().to_be_bytes());
        p[0xde..0xe6].copy_from_slice(&t.bpm.to_bits().to_be_bytes());
        p[0xe6..0xee].copy_from_slice(&t.ratio.to_bits().to_be_bytes());
    }
    p
}

/// Parse and apply the same sanity rules Syndicate applies before acting on a message.
pub fn decode(p: &[u8]) -> Option<Message> {
    if p.len() != LEN || p[..3] != MAGIC || p[3] != VERSION {
        return None;
    }
    let b: [u8; 5] = p[0xb7..0xbc].try_into().ok()?;
    let (flag, b8, b9, b10) = (b[0], b[1], b[2], b[3]);
    if flag > 1
        || b9 > if flag == 0 { 15 } else { 1 }
        || b10 >= 5
        || b8 > 69
        || (b8 != 0 && flag == 0)
    {
        return None;
    }
    let generation = u64_at(p, 0xc6);
    let timeline = (generation != 0).then(|| Timeline {
        generation,
        beat: f64_at(p, 0xce),
        link_beat: f64_at(p, 0xd6),
        bpm: f64_at(p, 0xde),
        ratio: f64_at(p, 0xe6),
    });
    let m = Message {
        kind: p[4],
        seq: u64_at(p, 0x05),
        term: u64_at(p, 0x0d),
        sender: get_str(p, 0x15, 32),
        master: get_str(p, 0x35, 32),
        arg: get_str(p, 0x55, 32),
        name: get_str(p, 0x75, 66),
        b,
        u16: u16::from_be_bytes([p[0xbc], p[0xbd]]),
        q: u64_at(p, 0xbe),
        timeline,
    };
    if m.kind == kind::TIMELINE && !m.timeline.is_some_and(|t| t.valid()) {
        return None;
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A heartbeat captured from Syndicate 1.1.10 (sequence/term values from the capture).
    fn captured_timeline() -> Vec<u8> {
        let mut p = vec![0u8; LEN];
        p[..5].copy_from_slice(b"APN\x06\x09");
        p[5..13].copy_from_slice(&0xe3cau64.to_be_bytes());
        p[13..21].copy_from_slice(&1u64.to_be_bytes());
        p[0x15..0x35].copy_from_slice(b"1fff5c80a99e4cd291e20c110ffde590");
        p[0x35..0x55].copy_from_slice(b"1fff5c80a99e4cd291e20c110ffde590");
        let name = b"Syndicate @ Gregorys-MacBook-Pro-2";
        p[0x75..0x75 + name.len()].copy_from_slice(name);
        p[0xc6..0xce].copy_from_slice(&1u64.to_be_bytes());
        p[0xce..0xd6].copy_from_slice(&0x40b2f518ca3e7d13u64.to_be_bytes());
        p[0xd6..0xde].copy_from_slice(&0x40b2f518ca3e7d13u64.to_be_bytes());
        p[0xde..0xe6].copy_from_slice(&128f64.to_bits().to_be_bytes());
        p[0xe6..0xee].copy_from_slice(&1f64.to_bits().to_be_bytes());
        p
    }

    #[test]
    fn decodes_a_captured_timeline_and_re_encodes_it_identically() {
        let raw = captured_timeline();
        let m = decode(&raw).unwrap();
        assert_eq!((m.kind, m.seq, m.term), (kind::TIMELINE, 0xe3ca, 1));
        assert_eq!(m.sender, "1fff5c80a99e4cd291e20c110ffde590");
        assert_eq!(m.master, m.sender);
        assert_eq!(m.name, "Syndicate @ Gregorys-MacBook-Pro-2");
        let t = m.timeline.unwrap();
        assert!((t.beat - 4853.096836).abs() < 1e-5);
        assert_eq!((t.bpm, t.ratio, t.generation), (128.0, 1.0, 1));
        assert_eq!(encode(&m).to_vec(), raw);
    }

    #[test]
    fn applies_syndicates_validation() {
        let mut raw = captured_timeline();
        raw[0xde..0xe6].copy_from_slice(&1000f64.to_bits().to_be_bytes());
        assert!(decode(&raw).is_none(), "BPM above 999");
        let mut raw = captured_timeline();
        raw[0xc6..0xce].fill(0);
        assert!(decode(&raw).is_none(), "timeline without generation");
        let mut raw = captured_timeline();
        raw[0xba] = 5;
        assert!(decode(&raw).is_none(), "deck field out of range");
        let mut raw = captured_timeline();
        raw[3] = 5;
        assert!(decode(&raw).is_none(), "other protocol version");
        assert!(decode(&raw[..100]).is_none());
    }

    #[test]
    fn non_timeline_messages_carry_no_v6_block() {
        let m = Message {
            kind: kind::REQUEST,
            seq: 1,
            term: 4,
            sender: "5ca1ab1e00004000800000000000d71c".into(),
            master: "1fff5c80a99e4cd291e20c110ffde590".into(),
            arg: "1fff5c80a99e4cd291e20c110ffde590".into(),
            name: "synctl @ DJ Link".into(),
            b: [0; 5],
            u16: 0,
            q: 0,
            timeline: None,
        };
        let p = encode(&m);
        assert!(p[0xc6..].iter().all(|&b| b == 0));
        assert_eq!(decode(&p).unwrap(), m);
    }
}
