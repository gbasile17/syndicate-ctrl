# syndicate-ctrl architecture

`syndicate-ctrl` builds the `synctl` executable. It translates hardware MIDI controls into Syndicate OSC commands and presents application feedback on supported devices.

## Ownership

- The bridge loop owns the UDP feedback socket and authoritative application state.
- Each MIDI input connection owns a bounded queue and a connection generation.
- The Push presentation worker owns USB display and LED output.
- Each LC6000 has independent deck selection, held-control state, pitch pickup, and an LED worker.
- The local HTTP server reads status snapshots. It has no playback-control endpoints.

## Data flow

```text
Push 2 MIDI ──────────┐
LC6000 1 MIDI ────────┼──> input mapping ──> OSC commands ──> Syndicate
LC6000 2 MIDI ────────┘                                      │
                                                            │ OSC feedback
                                                            ▼
                         status page <── application state ──┬──> Push display / LEDs
                                                            └──> LC6000 LEDs
```

## Safety and recovery

Syndicate owns playback state. The bridge does not assume that sending a command means it succeeded.
Encoder and fader changes wait for feedback where implemented. Mode settings without feedback are not presented as confirmed state.

Device discovery and output retries use bounded backoff. macOS run-loop servicing keeps CoreMIDI endpoint discovery current.
Failed output handles are closed and recreated without restarting the control loop.

On a detected connection loss, pending gestures and queued changes are discarded. Held cues receive one best-effort release attempt; commands are never retained for replay into a later application session.
The bridge waits for required transport feedback before enabling controls again.

UDP does not guarantee delivery, and the application provides no session identifier. Short restarts can be undetectable. Recovery therefore requires hardware testing and manual playback checks after interruptions.

## Scope

The current mapping covers the Push 2 and up to two LC6000 PRIME controllers. See the [control guide](control-guide.md) for assignments and limitations.
The LC6000 jog LCD and scratch behavior remain outside the documented protocol/API available to this implementation.

The implementation is organized by responsibility rather than device UI layout. New controllers should have independent identity, state, recovery, and output handling, while sharing authoritative application feedback.
