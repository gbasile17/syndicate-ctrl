//! Pro DJ Link packet layouts used by the virtual player.
//!
//! Templates are the ones published by Deep Symmetry (beat-link `VirtualCdj`, dysentery analysis):
//! <https://djl-analysis.deepsymmetry.org/>. Offsets below are absolute packet offsets unless named
//! `*_PAYLOAD`, whose indices are relative to byte 0x1f (just after the 20-byte device name).

pub const ANNOUNCE_PORT: u16 = 50000;
pub const BEAT_PORT: u16 = 50001;
pub const STATUS_PORT: u16 = 50002;

pub const MAGIC: [u8; 10] = *b"Qspt1WmJOL";
pub const NAME_OFFSET: usize = 0x0c;
pub const NAME_LEN: usize = 0x14;
/// Header (magic, type, name) length for port 50001/50002 packets.
pub const HEADER_LEN: usize = 0x1f;

// Port 50000 packet types.
pub const T_CLAIM2: u8 = 0x02;
pub const T_CLAIM3: u8 = 0x04;
pub const T_KEEPALIVE: u8 = 0x06;
pub const T_DEFENSE: u8 = 0x08;
// Port 50001 / 50002 packet types.
pub const T_CDJ_STATUS: u8 = 0x0a;
pub const T_MASTER_REQUEST: u8 = 0x26;
pub const T_MASTER_RESPONSE: u8 = 0x27;
pub const T_BEAT: u8 = 0x28;
pub const T_MIXER_STATUS: u8 = 0x29;
pub const T_SYNC_CONTROL: u8 = 0x2a;

const KEEPALIVE: [u8; 0x36] = [
    0x51, 0x73, 0x70, 0x74, 0x31, 0x57, 0x6d, 0x4a, 0x4f, 0x4c, 0x06, 0x00, 0x62, 0x65, 0x61, 0x74,
    0x2d, 0x6c, 0x69, 0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x02, 0x00, 0x36, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00, 0x01, 0x64,
];
const HELLO: [u8; 0x26] = [
    0x51, 0x73, 0x70, 0x74, 0x31, 0x57, 0x6d, 0x4a, 0x4f, 0x4c, 0x0a, 0x00, 0x62, 0x65, 0x61, 0x74,
    0x2d, 0x6c, 0x69, 0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x04, 0x00, 0x26, 0x01, 0x40,
];
const CLAIM1: [u8; 0x2c] = [
    0x51, 0x73, 0x70, 0x74, 0x31, 0x57, 0x6d, 0x4a, 0x4f, 0x4c, 0x00, 0x00, 0x62, 0x65, 0x61, 0x74,
    0x2d, 0x6c, 0x69, 0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x03, 0x00, 0x2c, 0x0d, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const CLAIM2: [u8; 0x32] = [
    0x51, 0x73, 0x70, 0x74, 0x31, 0x57, 0x6d, 0x4a, 0x4f, 0x4c, 0x02, 0x00, 0x62, 0x65, 0x61, 0x74,
    0x2d, 0x6c, 0x69, 0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x03, 0x00, 0x32, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00,
    0x01, 0x00,
];
const CLAIM3: [u8; 0x26] = [
    0x51, 0x73, 0x70, 0x74, 0x31, 0x57, 0x6d, 0x4a, 0x4f, 0x4c, 0x04, 0x00, 0x62, 0x65, 0x61, 0x74,
    0x2d, 0x6c, 0x69, 0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x03, 0x00, 0x26, 0x0d, 0x00,
];
const DEFENSE: [u8; 0x29] = [
    0x51, 0x73, 0x70, 0x74, 0x31, 0x57, 0x6d, 0x4a, 0x4f, 0x4c, 0x08, 0x00, 0x62, 0x65, 0x61, 0x74,
    0x2d, 0x6c, 0x69, 0x6e, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x02, 0x00, 0x29, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const BEAT_PAYLOAD: [u8; 0x41] = [
    0x01, 0x00, 0x0d, 0x00, 0x3c, 0x01, 0x01, 0x01, 0x01, 0x02, 0x02, 0x02, 0x02, 0x10, 0x10, 0x10,
    0x10, 0x04, 0x04, 0x04, 0x04, 0x20, 0x20, 0x20, 0x20, 0x08, 0x08, 0x08, 0x08, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0b, 0x00, 0x00,
    0x0d,
];
const STATUS_PAYLOAD: [u8; 0xfd] = [
    0x01, 0x04, 0x00, 0x00, 0xf8, 0x00, 0x00, 0x01, 0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xa0, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x04, 0x04, 0x00, 0x00, 0x00,
    0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x31, 0x2e, 0x34,
    0x33, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00, 0x10, 0x00,
    0x00, 0x80, 0x00, 0x00, 0x00, 0x7f, 0xff, 0xff, 0xff, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0f, 0x01, 0x00,
    0x00, 0x12, 0x34, 0x56, 0x78, 0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x15, 0x00, 0x00, 0x07, 0x61, 0x00, 0x00, 0x06, 0x2f,
];
const SYNC_CONTROL_PAYLOAD: [u8; 0x0d] = [
    0x01, 0x00, 0x0d, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x0f,
];
const MASTER_REQUEST_PAYLOAD: [u8; 0x09] = [0x01, 0x00, 0x0d, 0x00, 0x04, 0x00, 0x00, 0x00, 0x0d];
const MASTER_RESPONSE_PAYLOAD: [u8; 0x0d] = [
    0x01, 0x00, 0x0d, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x01,
];

/// Identity of our virtual player on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub number: u8,
    pub mac: [u8; 6],
    pub ip: [u8; 4],
}

fn put_name(buf: &mut [u8], at: usize, name: &str) {
    buf[at..at + NAME_LEN].fill(0);
    let bytes = name.as_bytes();
    let n = bytes.len().min(NAME_LEN);
    buf[at..at + n].copy_from_slice(&bytes[..n]);
}

fn put_be(buf: &mut [u8], at: usize, len: usize, value: u64) {
    for i in 0..len {
        buf[at + i] = (value >> (8 * (len - 1 - i))) as u8;
    }
}

pub fn be(buf: &[u8], at: usize, len: usize) -> u64 {
    buf[at..at + len]
        .iter()
        .fold(0, |acc, &b| (acc << 8) | u64::from(b))
}

/// Port 50001/50002 packet: magic, type, 20-byte name, then payload (payload[0] lands at 0x1f).
fn assemble(kind: u8, name: &str, payload: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(HEADER_LEN + payload.len());
    p.extend_from_slice(&MAGIC);
    p.push(kind);
    p.extend_from_slice(&[0; NAME_LEN]);
    put_name(&mut p, 0x0b, name);
    p.extend_from_slice(payload);
    p
}

// ---------------------------------------------------------------- port 50000: presence

pub fn hello(id: &Identity) -> Vec<u8> {
    let mut p = HELLO.to_vec();
    put_name(&mut p, NAME_OFFSET, &id.name);
    p
}

pub fn claim1(id: &Identity, counter: u8) -> Vec<u8> {
    let mut p = CLAIM1.to_vec();
    put_name(&mut p, NAME_OFFSET, &id.name);
    p[0x24] = counter;
    p[0x26..0x2c].copy_from_slice(&id.mac);
    p
}

pub fn claim2(id: &Identity, counter: u8) -> Vec<u8> {
    let mut p = CLAIM2.to_vec();
    put_name(&mut p, NAME_OFFSET, &id.name);
    p[0x24..0x28].copy_from_slice(&id.ip);
    p[0x28..0x2e].copy_from_slice(&id.mac);
    p[0x2e] = id.number;
    p[0x2f] = counter;
    p[0x31] = 2; // a specific number, not auto-assigned
    p
}

pub fn claim3(id: &Identity, counter: u8) -> Vec<u8> {
    let mut p = CLAIM3.to_vec();
    put_name(&mut p, NAME_OFFSET, &id.name);
    p[0x24] = id.number;
    p[0x25] = counter;
    p
}

pub fn keepalive(id: &Identity, peers: u8) -> Vec<u8> {
    let mut p = KEEPALIVE.to_vec();
    put_name(&mut p, NAME_OFFSET, &id.name);
    p[0x24] = id.number;
    p[0x26..0x2c].copy_from_slice(&id.mac);
    p[0x2c..0x30].copy_from_slice(&id.ip);
    p[0x30] = peers.max(1);
    p
}

pub fn defense(id: &Identity) -> Vec<u8> {
    let mut p = DEFENSE.to_vec();
    put_name(&mut p, NAME_OFFSET, &id.name);
    p[0x24] = id.number;
    p[0x25..0x29].copy_from_slice(&id.ip);
    p
}

/// A device seen on port 50000.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announce {
    pub kind: u8,
    pub name: String,
    pub number: u8,
    pub ip: [u8; 4],
}

fn name_at(p: &[u8], at: usize) -> String {
    let raw = &p[at..at + NAME_LEN];
    let end = raw.iter().position(|&b| b == 0).unwrap_or(NAME_LEN);
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

/// Parse keep-alives (number + IP) and the number-claim / defense packets that name a number.
pub fn parse_announce(p: &[u8]) -> Option<Announce> {
    if p.len() < 0x25 || p[..10] != MAGIC {
        return None;
    }
    let kind = p[0x0a];
    let name = name_at(p, NAME_OFFSET);
    match kind {
        T_KEEPALIVE if p.len() >= 0x30 => Some(Announce {
            kind,
            name,
            number: p[0x24],
            ip: p[0x2c..0x30].try_into().ok()?,
        }),
        T_CLAIM2 if p.len() >= 0x2f => Some(Announce {
            kind,
            name,
            number: p[0x2e],
            ip: p[0x24..0x28].try_into().ok()?,
        }),
        T_CLAIM3 | T_DEFENSE => Some(Announce {
            kind,
            name,
            number: p[0x24],
            ip: [0; 4],
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------- port 50002: status

/// State we report about ourselves in CDJ status packets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OurStatus {
    pub playing: bool,
    pub master: bool,
    pub synced: bool,
    pub on_air: bool,
    pub bpm: f64,
    /// Beat counter (1 = first beat) and position within the bar (1..=4).
    pub beat: u32,
    pub beat_in_bar: u8,
    pub sync_counter: u32,
    /// 0xff normally; the device we are yielding master to during a handoff.
    pub yielding_to: u8,
    pub packet_counter: u32,
}

pub fn cdj_status(id: &Identity, s: &OurStatus) -> Vec<u8> {
    let mut q = STATUS_PAYLOAD;
    let d = id.number;
    q[0x02] = d;
    q[0x05] = d;
    q[0x08] = u8::from(s.playing);
    q[0x09] = d;
    q[0x5c] = if s.playing { 3 } else { 5 };
    put_be(&mut q, 0x65, 4, u64::from(s.sync_counter));
    q[0x6a] = 0x84
        | if s.playing { 0x40 } else { 0 }
        | if s.master { 0x20 } else { 0 }
        | if s.synced { 0x10 } else { 0 }
        | if s.on_air { 0x08 } else { 0 };
    q[0x6c] = if s.playing { 0x7a } else { 0x7e };
    put_be(
        &mut q,
        0x73,
        2,
        (s.bpm * 100.0).round().clamp(0.0, 65_535.0) as u64,
    );
    q[0x7e] = if s.playing { 9 } else { 1 };
    q[0x7f] = u8::from(s.master);
    q[0x80] = s.yielding_to;
    put_be(&mut q, 0x81, 4, u64::from(s.beat));
    q[0x87] = s.beat_in_bar;
    put_be(&mut q, 0xa9, 4, u64::from(s.packet_counter));
    assemble(T_CDJ_STATUS, &id.name, &q)
}

/// What we need from other devices' status packets (CDJ 0x0a or mixer 0x29 on port 50002).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeerStatus {
    pub number: u8,
    pub is_mixer: bool,
    pub playing: bool,
    pub master: bool,
    pub synced: bool,
    /// Device the master is handing off to (None = 0xff, no handoff).
    pub yielding_to: Option<u8>,
    pub sync_counter: Option<u32>,
    /// Effective BPM (track BPM x pitch), when known.
    pub bpm: Option<f64>,
}

pub fn parse_status(p: &[u8]) -> Option<PeerStatus> {
    if p.len() < 0x24 || p[..10] != MAGIC {
        return None;
    }
    let number = p[0x21];
    match p[0x0a] {
        T_CDJ_STATUS if p.len() >= 0xcc => {
            let f = p[0x89];
            let bpm = be(p, 0x92, 2);
            let pitch = be(p, 0x8d, 3) as f64 / f64::from(0x10_0000);
            Some(PeerStatus {
                number,
                is_mixer: false,
                playing: p.len() >= 0xd4 && f & 0x40 != 0,
                master: f & 0x20 != 0,
                synced: f & 0x10 != 0,
                yielding_to: (p[0x9f] != 0xff).then_some(p[0x9f]),
                sync_counter: Some(be(p, 0x84, 4) as u32),
                bpm: (bpm != 0xffff).then(|| bpm as f64 / 100.0 * pitch),
            })
        }
        T_MIXER_STATUS if p.len() >= 0x38 => {
            let f = p[0x27];
            let bpm = be(p, 0x2e, 2);
            let pitch = be(p, 0x28, 4) as f64 / f64::from(0x10_0000);
            Some(PeerStatus {
                number,
                is_mixer: true,
                playing: f & 0x40 != 0,
                master: f & 0x20 != 0,
                synced: f & 0x10 != 0,
                yielding_to: (p[0x36] != 0xff).then_some(p[0x36]),
                sync_counter: None,
                bpm: (bpm != 0xffff && bpm != 0).then(|| bpm as f64 / 100.0 * pitch),
            })
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- port 50001: beats and sync

/// Beat packet (broadcast to port 50001). `beat_ms` is the beat length in ms at the current tempo.
pub fn beat(id: &Identity, bpm: f64, beat_in_bar: u8) -> Vec<u8> {
    let mut q = BEAT_PAYLOAD;
    let beat_ms = 60_000.0 / bpm.max(1.0);
    let ms = |beats: f64| (beat_ms * beats).round() as u64;
    q[0x02] = id.number;
    put_be(&mut q, 0x05, 4, ms(1.0));
    put_be(&mut q, 0x09, 4, ms(2.0));
    put_be(&mut q, 0x11, 4, ms(4.0));
    put_be(&mut q, 0x19, 4, ms(8.0));
    let beats_left = 5.0 - f64::from(beat_in_bar.clamp(1, 4));
    put_be(&mut q, 0x0d, 4, ms(beats_left));
    put_be(&mut q, 0x15, 4, ms(beats_left + 4.0));
    put_be(
        &mut q,
        0x3b,
        2,
        (bpm * 100.0).round().clamp(0.0, 65_535.0) as u64,
    );
    q[0x3d] = beat_in_bar;
    q[0x40] = id.number;
    assemble(T_BEAT, &id.name, &q)
}

/// Sync control to a player: 0x10 sync on, 0x20 sync off, 0x01 become master.
pub fn sync_control(id: &Identity, command: u8) -> Vec<u8> {
    let mut q = SYNC_CONTROL_PAYLOAD;
    q[0x02] = id.number;
    q[0x08] = id.number;
    q[0x0c] = command;
    assemble(T_SYNC_CONTROL, &id.name, &q)
}

/// Ask the current master to hand the role to us.
pub fn master_request(id: &Identity) -> Vec<u8> {
    let mut q = MASTER_REQUEST_PAYLOAD;
    q[0x02] = id.number;
    q[0x08] = id.number;
    assemble(T_MASTER_REQUEST, &id.name, &q)
}

/// Agree to hand the master role to the device that asked.
pub fn master_response(id: &Identity) -> Vec<u8> {
    let mut q = MASTER_RESPONSE_PAYLOAD;
    q[0x02] = id.number;
    q[0x08] = id.number;
    assemble(T_MASTER_RESPONSE, &id.name, &q)
}

/// Commands that arrive on port 50001 and concern us.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Another device asks us (the master) to yield to it.
    MasterRequest { from: u8 },
    /// The master we asked agrees (`yielded`) to hand over.
    MasterResponse { from: u8, yielded: bool },
    /// Sync on/off or become-master instruction (from a mixer or another player).
    SyncControl { from: u8, command: u8 },
    /// A beat from another device: effective BPM (track BPM x pitch) and position in the bar.
    Beat { from: u8, bpm: f64, beat_in_bar: u8 },
}

pub fn parse_command(p: &[u8]) -> Option<Command> {
    if p.len() < 0x24 || p[..10] != MAGIC {
        return None;
    }
    let from = p[0x21];
    match p[0x0a] {
        T_MASTER_REQUEST => Some(Command::MasterRequest { from }),
        T_MASTER_RESPONSE if p.len() >= 0x2c => Some(Command::MasterResponse {
            from,
            yielded: p[0x2b] == 1,
        }),
        T_SYNC_CONTROL if p.len() >= 0x2c => Some(Command::SyncControl {
            from,
            command: p[0x2b],
        }),
        T_BEAT if p.len() >= 0x5d => {
            let pitch = be(p, 0x55, 3) as f64 / f64::from(0x10_0000);
            Some(Command::Beat {
                from,
                bpm: be(p, 0x5a, 2) as f64 / 100.0 * pitch,
                beat_in_bar: p[0x5c],
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> Identity {
        Identity {
            name: "Syndicate".into(),
            number: 3,
            mac: [1, 2, 3, 4, 5, 6],
            ip: [169, 254, 15, 235],
        }
    }

    #[test]
    fn lengths_match_the_published_layouts() {
        let s = OurStatus {
            playing: true,
            master: true,
            synced: false,
            on_air: false,
            bpm: 128.0,
            beat: 1,
            beat_in_bar: 1,
            sync_counter: 1,
            yielding_to: 0xff,
            packet_counter: 1,
        };
        assert_eq!(keepalive(&id(), 2).len(), 0x36);
        assert_eq!(hello(&id()).len(), 0x26);
        assert_eq!(hello(&id())[0x0a], 0x0a);
        assert_eq!(claim1(&id(), 1)[0x0a], 0x00);
        assert_eq!(claim1(&id(), 1).len(), 0x2c);
        assert_eq!(claim2(&id(), 1).len(), 0x32);
        assert_eq!(claim3(&id(), 1).len(), 0x26);
        assert_eq!(cdj_status(&id(), &s).len(), 0x11c);
        assert_eq!(beat(&id(), 128.0, 1).len(), 0x60);
        assert_eq!(sync_control(&id(), 0x10).len(), 0x2c);
        assert_eq!(master_request(&id()).len(), 0x28);
        assert_eq!(master_response(&id()).len(), 0x2c);
    }

    #[test]
    fn keepalive_carries_identity() {
        let p = keepalive(&id(), 3);
        assert_eq!(&p[..10], &MAGIC);
        assert_eq!(p[0x0a], T_KEEPALIVE);
        assert_eq!(&p[0x0c..0x15], b"Syndicate");
        assert_eq!(p[0x24], 3);
        assert_eq!(&p[0x26..0x2c], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&p[0x2c..0x30], &[169, 254, 15, 235]);
        let a = parse_announce(&p).unwrap();
        assert_eq!(
            (a.number, a.ip, a.name.as_str()),
            (3, [169, 254, 15, 235], "Syndicate")
        );
    }

    #[test]
    fn our_status_parses_back_with_the_peer_parser() {
        let s = OurStatus {
            playing: true,
            master: true,
            synced: true,
            on_air: false,
            bpm: 127.46,
            beat: 33,
            beat_in_bar: 1,
            sync_counter: 7,
            yielding_to: 2,
            packet_counter: 9,
        };
        let p = cdj_status(&id(), &s);
        assert_eq!(&p[0x0b..0x14], b"Syndicate");
        assert_eq!(p[0x21], 3);
        assert_eq!(p[0x89], 0x84 | 0x40 | 0x20 | 0x10);
        assert_eq!(be(&p, 0x92, 2), 12746);
        assert_eq!(be(&p, 0xa0, 4), 33);
        assert_eq!(p[0xa6], 1);
        let peer = parse_status(&p).unwrap();
        assert_eq!(peer.number, 3);
        assert!(peer.playing && peer.master && peer.synced && !peer.is_mixer);
        assert_eq!(peer.yielding_to, Some(2));
        assert_eq!(peer.sync_counter, Some(7));
        assert!((peer.bpm.unwrap() - 127.46).abs() < 1e-9);
    }

    #[test]
    fn beat_packet_timing_fields() {
        let p = beat(&id(), 120.0, 3);
        assert_eq!(p[0x0a], T_BEAT);
        assert_eq!(p[0x21], 3);
        assert_eq!(be(&p, 0x24, 4), 500); // next beat
        assert_eq!(be(&p, 0x28, 4), 1000); // second beat
        assert_eq!(be(&p, 0x2c, 4), 1000); // next bar: beats 4 and 1 left -> 2 beats
        assert_eq!(be(&p, 0x30, 4), 2000); // fourth beat
        assert_eq!(be(&p, 0x34, 4), 3000); // second bar
        assert_eq!(be(&p, 0x38, 4), 4000); // eighth beat
        assert_eq!(be(&p, 0x5a, 2), 12000);
        assert_eq!(p[0x5c], 3);
        assert_eq!(p[0x5f], 3);
        assert_eq!(be(&p, 0x54, 4), 0x0010_0000, "pitch = normal");
    }

    #[test]
    fn commands_round_trip() {
        let mut other = id();
        other.number = 2;
        assert_eq!(
            parse_command(&master_request(&other)),
            Some(Command::MasterRequest { from: 2 })
        );
        assert_eq!(
            parse_command(&master_response(&other)),
            Some(Command::MasterResponse {
                from: 2,
                yielded: true
            })
        );
        assert_eq!(
            parse_command(&sync_control(&other, 0x01)),
            Some(Command::SyncControl {
                from: 2,
                command: 0x01
            })
        );
        assert_eq!(
            parse_command(&beat(&other, 128.0, 3)),
            Some(Command::Beat {
                from: 2,
                bpm: 128.0,
                beat_in_bar: 3
            })
        );
    }

    #[test]
    fn rejects_foreign_packets() {
        assert!(parse_status(b"not a dj link packet at all, really not at all").is_none());
        assert!(parse_announce(&[0; 0x40]).is_none());
        assert!(parse_command(&[0; 0x40]).is_none());
    }
}
