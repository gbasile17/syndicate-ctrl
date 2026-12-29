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

## Two-way sync: a player as master (`--syndicate-net`)

With `--syndicate-net` (or `djlink.syndicate_net = true`), master can move freely:

```text
Player master   : XDJ ──DJ Link──> synctl ──Syndicate NET (master) + Ableton Link──> Syndicate (FOLLOW)
Syndicate master: Syndicate ──Ableton Link──> synctl (DJ Link master) ──DJ Link──> XDJs in BEAT SYNC
```

- When a player becomes tempo master (MASTER pressed on an XDJ), synctl asks Syndicate for the
  network clock over **Syndicate NET** (Syndicate's own multi-machine protocol, reverse-engineered,
  see [syndicate-net-notes.md](syndicate-net-notes.md)). Syndicate shows FOLLOW and follows Ableton
  Link, which synctl drives from the player's tempo and beat packets (phase corrected within 2 ms).
- When the player gives up master (or stops reporting for 2 s), synctl hands the clock back.
- When the DJ takes the clock back in Syndicate (header/deck MASTER, MAKE MASTER), synctl hands it
  over at once and takes DJ Link master again, so the players follow Syndicate.
- On exit synctl always hands the clock back, so Syndicate is never left locked in FOLLOW.

Requirements: Syndicate's **ENABLE SYNDICATE NET** on, and macOS **Local Network** permission for the
app that runs synctl (Terminal, VS Code, ...) and for Syndicate. Tested with Syndicate 1.1.10; a
Syndicate update can change the private protocol (synctl then logs nothing about Syndicate NET
grants and Syndicate stays master).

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

Syndicate NET mode was tested end to end against Syndicate 1.1.10 with a simulated master player
(100 BPM): Syndicate granted the clock, Link (and Syndicate) went to 100 BPM, and the clock was handed
back about 2 s after the player stopped.
