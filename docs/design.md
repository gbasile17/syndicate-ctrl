# syndicate-ctrl architecture

`syndicate-ctrl` builds the `synctl` executable. It translates hardware MIDI controls into Syndicate OSC commands and presents application feedback on supported devices.

## Ownership

- The bridge loop owns the UDP feedback socket and authoritative application state, with no device-specific mapping or output lifecycle.
- Each MIDI input connection owns a bounded queue and a connection generation.
- The Push presentation worker owns USB display and LED output.
- Each optional controller module has its own held-control state, connection generation, and LED worker.
- The local HTTP server reads status snapshots. It has no playback-control endpoints.

## Data flow

```text
Push 2 MIDI ───────────┐
Controller module MIDI ─┴──> input mapping ──> OSC commands ──> Syndicate
                                                              │
                                                              │ OSC feedback
                                                              ▼
                         status page <── application state ──┬──> Push display / LEDs
                                                             └──> module LEDs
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

The built-in mapping covers the Push 2. A `simple-midi` reference module shows how to add other controllers. See the [control guide](control-guide.md) for assignments and limitations.
Turntable-style controllers are out of scope: Syndicate has no documented scratch or jog-position API.

## Controller module boundary

`src/devices/mod.rs` defines the compiled `Driver` interface and registration descriptor. `registry.rs` is the single module factory table.
The generic runtime owns MIDI discovery, connection generations, readiness gates, reset filtering, status, and output workers for all controllers, including the Push.
Registrations can attach a device-owned service for specialized output. The Push service owns its USB/LED worker and virtual eject MIDI endpoint.
Protocol modules receive read-only application state and return typed actions or complete LED frames. They do not own OSC sockets.
`devices/controls.rs` provides shared absolute pickup logic; `devices/action.rs` centralizes common command routes and validates values.

The Push and optional modules all use this runtime. Device-local state, such as requested browser focus and eject-hold indicators, remains inside each adapter and is overlaid only for its presentation.
A device reconnect resets that device, while application loss resets all modules. The runtime requests a feedback resend when an input connection changes.
This is a compiled module API, not a dynamic plugin ABI. See [Adding a controller module](adding-a-controller.md) for the extension workflow and current boundaries.
