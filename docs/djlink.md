# Syndicate as the Pro DJ Link tempo master

Syndicate has no Pro DJ Link support, but it always joins **Ableton Link**. `synctl` joins the
same Link session and appears on the DJ Link network as an extra player (for example player 3).
While it is tempo master, players in **BEAT SYNC** follow Syndicate's tempo and beat.

```text
Syndicate ──Ableton Link──> synctl (virtual player 3) ──Pro DJ Link──> players 1, 2 in BEAT SYNC
```

## Run

```sh
cargo build --release
./target/release/synctl djlink --sync 1 --sync 2      # foreground, one status line per second
# or set [djlink] enabled = true and use `synctl run` (Push bridge + DJ Link together)
```

Typical output:

```text
djlink: player 3 "Syndicate" on en7 (169.254.15.235, broadcast 169.254.255.255)
djlink: joined the DJ Link network
djlink: became master (no other master)
djlink: MASTER | Link 124.00 BPM, 1 peer(s) | players: 1 XDJ-1000 SYNC, 2 XDJ-1000 SYNC
```

## Requirements

- The computer is on the DJ Link network (mixer LINK hub or a switch). Automatic interface choice
  prefers link-local `169.254.x.x`; set `--interface` / `djlink.interface` if needed.
- **rekordbox must not run on the same computer**: both need UDP ports 50000–50002.
- `player_number` must be 1–4 and unused by real players (status packets require it).
- Tracks on the players need rekordbox beat grids (normal BEAT SYNC rule).

## Behaviour

| Situation | What synctl does |
| --- | --- |
| Syndicate in the Link session, nobody is master | Becomes master immediately |
| A player is master | Asks it to hand over (standard takeover request) |
| DJ presses MASTER on a player | Hands over and does not fight back while that player is master |
| That player gives up master | Takes the role back |
| Mixer / player sends "become master" | Takes the role back at once |
| Syndicate leaves the Link session (0 peers) | Reports stopped and releases master |
| `sync_players` / `--sync N` | Switches those players into BEAT SYNC once when they appear |

Status packets (every 200 ms) carry the Link tempo; beat packets are broadcast on every Link beat
(beat-within-bar from Link quantum 4). Players align beats; downbeat alignment is not guaranteed.

## Tuning and diagnostics

- `--latency-ms` / `djlink.latency_ms` shifts beat packets (+ later, − earlier). Adjust by ear
  until the players and Syndicate's output sound tight.
- `SYNCTL_DJLINK_TRACE=1` prints the send error of every beat packet (normally under 1 ms).
- `--always-play` reports playing without any Link peer (network tests without Syndicate).

## Status

Implemented from the Deep Symmetry protocol analysis and beat-link packet templates; unit-tested
(packet layouts, handoff state machine) and smoke-tested on one Mac (claim, keep-alive, beat
timing). **Not yet tested with real players.** First hardware test: XDJ-1000 MK1 players 1 and 2.
