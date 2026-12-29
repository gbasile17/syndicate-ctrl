# Syndicate NET reverse-engineering notes (Syndicate 1.1.10, macOS arm64)

Interoperability research for synctl. No public specification exists (user guide 11.5 only).

## Transport (from the binary + lsof)
- Discovery/sync: UDP **20871**, multicast group **239.255.71.71** (TTL 1, loopback on,
  IP_MULTICAST_IF per interface), via juce::DatagramSocket in `syndicate::sync::NetworkDiscovery::run()`.
  Datagram sizes written: **238** (sync `network::Message`), **320** (library `Announcement`), **385** (?).
- TCP **20872**: listening (session / library server, `syndicate::library::TrackLibraryServer`).
- Ableton Link: UDP 20808 (standard). OSCpilot: TCP 49763.

## Sync message: 238 bytes, `syndicate::sync::network::encode(Message const&)` @0x100210bfc
| Offset | Size | Content |
|---|---|---|
| 0x00 | 3 | magic `APN` |
| 0x03 | 1 | protocol version = 6 (v6 adds 0xc6..0xed) |
| 0x04 | 1 | Message+0x00 (kind) |
| 0x05 | 8 | Message+0x08, u64 big-endian |
| 0x0d | 8 | Message+0x58, u64 big-endian |
| 0x15 | 32 | string Message+0x10 (zero padded) |
| 0x35 | 32 | string Message+0x60 |
| 0x55 | 32 | string Message+0x40 |
| 0x75 | 66 | string Message+0x28 |
| 0xb7 | 1 | Message+0x78 |
| 0xb8 | 1 | Message+0x7c (int) |
| 0xb9 | 1 | Message+0x80 |
| 0xba | 1 | Message+0x84 + 1 (int, -1 default -> 0) |
| 0xbb | 1 | Message+0x88 |
| 0xbc | 2 | Message+0x8c, u16 BE |
| 0xbe | 8 | Message+0x90, 64-bit BE (double bits?) |
| 0xc6 | 8 | Message+0xb8 (v6) |
| 0xce | 8 | Message+0x98 (v6) |
| 0xd6 | 8 | Message+0xa0 (v6) |
| 0xde | 8 | Message+0xa8 (v6) |
| 0xe6 | 8 | Message+0xb0 (v6) |
v6 fields are filled from `SyncManager::networkTimelineReference()` (timeline anchor) in requestMaster.

## Relevant symbols
syndicate::sync::network::{encode, decode(array<u8,238>), Ownership::{heartbeat, request, handoff,
owns, masterAlive, assignNumber, packet(Kind, string)}, handoffCandidate, Version},
syndicate::sync::NetworkSession::{requestMaster, applyOwnership, send, serviceDeckHandoff},
syndicate::sync::SyncManager::{networkTimelineReference, setNetworkTempoAllowed, alignDeckClock}.

## Blocker for live capture
macOS Local Network privacy: the terminal host (VS Code) gets `EHOSTUNREACH` on multicast
send/receive. Grant Local Network access to Visual Studio Code (and confirm Syndicate has it).

## Live findings (Local Network permission granted)
Syndicate as master multicasts every 50 ms a kind-9 packet and every 500 ms kinds 5, 1, 7 (+ 320-byte
`APL\x01` library announcements). Wire fields confirmed:
- 0x05 u64 = per-sender sequence number; 0x0d u64 = **term** (election epoch).
- 0x15 sender instance id (32 hex chars, UUID without dashes); 0x35 **master id**; 0x55 argument/target id;
  0x75 display name ("Syndicate @ <computer>").
- kind 7: 0xbb = 4 (decks), 0xbc u16 = 1, 0xbe u64 = 1 (player/first deck number?).
- kind 9 timeline (v6 block): 0xc6 u64 = 1 (valid), 0xce f64 = beat, 0xd6 f64 = link beat,
  0xde f64 = **BPM**, 0xe6 f64 = 1.0. No host timestamp: followers use arrival time.
Kinds (from the code): 1 heartbeat, 2 request (to the live master), 3 sent by the master granting the
role (term+1, master/arg = new master), 4 claim (no live master, term+1), 5 deck-handoff service,
6 handoff(target, deck), 7 status, 8 (UI action), 9 timeline.

## Handoff test (works)
Sending kind 2 (sender = our id, master = Syndicate id, arg = Syndicate id, term = current) three times
made Syndicate reply with kind 3 (term+1, master = arg = our id); it stopped sending kind 9 and its
heartbeats named us as master. Sending kind 3 (term+1, master = arg = Syndicate id) gave the role
back; its kind-9 timeline resumed. A follower does not push tempo into Ableton Link (Link stayed 128).

## The clock is Ableton Link (confirmed)
Syndicate NET elects the clock owner; the tempo/phase itself travels over **Ableton Link**. A follower
does not send tempo to Link; it follows Link. Kind 9 carries (Syndicate beat, Link beat, BPM) so a
follower can apply the master's beat-origin offset (guide: "Master-deck cues ... separate Syndicate beat
origin without resetting other Link apps"). Symbols: SyncManager::updateReplayLink,
linkReferenceBeatAtHostMicros, ReplayClock.

Test (passes): probe took NET master (kind 2 -> granted kind 3), sent heartbeats (kinds 5,1,7 every
500 ms) + kind 9 every 50 ms (master = our id, ref = [1, beat, beat, BPM, 1.0]) and committed 100 BPM to
the Link session. Syndicate's OSC feedback Header/BPM went 128 -> 100. After handing back (kind 3,
term+1, master = arg = Syndicate id) Syndicate stayed master at 100 BPM (restored with OSC Header/BPM).

## Receive-side validation (timerCallback, inlined decode)
0xb7 bool (<2); 0xb9 <= (0xb7 ? 1 : 15); 0xba < 5 (deck+1); 0xb8 <= 69 and (0xb8 == 0 or 0xb7);
kind 6 needs 0xba != 0 and arg == own id; kind 9 accepted only if master field == current master and
TimelineReference valid: |beat| < 1e9, 0 <= linkBeat < 65536, 0 <= BPM <= 999, 0 < ratio <= 1,
1 <= generation (u64 at 0xc6) < 2^52.

## Notes for an implementation
- Handing back with kind 3 needs term > Syndicate's current term (read it from its heartbeats).
- While we hold master, Syndicate's tempo controls are locked (FOLLOW). Always hand back on exit.

## Implementation in synctl
`src/snet/packets.rs` (encode/decode with the validation above), `src/snet/session.rs` (election:
request -> grant, claim when nobody leads, heartbeats 5/1/7 every 500 ms and timeline 9 every 50 ms
while leading, hand back on request / when not wanted / on exit), `src/snet/mod.rs` (multicast socket,
joins 239.255.71.71 on every IPv4 interface). Used by `synctl djlink --syndicate-net`.
Our status message advertises one deck numbered 200 (Syndicate validates 1-4 decks and first deck +
count <= 261) so it does not take Syndicate's deck numbers.
