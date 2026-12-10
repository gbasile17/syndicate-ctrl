# syndicate-ctrl

A Rust MIDI-to-OSC bridge for controlling **Syndicate** with an **Ableton Push 2** and up to two **Denon DJ LC6000 PRIME** controllers.

The executable is **`synctl`**.

## Features

- Four-deck Push mapping: hot cues, transport, loops, bar jumps, tempo, volume, and browser navigation.
- Push USB display and feedback-driven pad LEDs.
- Independent LC6000 deck selection with **Shift + Slip**, then **pad 1–4**.
- LC6000 transport, hot cues, loop controls, pitch-fader pickup, browser/load controls, and LED feedback.
- Automatic recovery from MIDI disconnects, output failures, and application feedback loss.
- Read-only local status dashboard at **http://127.0.0.1:9097/**.

Syndicate remains authoritative. The bridge follows OSC feedback and discards pending actions during recovery rather than replaying them later.

## Status and requirements

Developed on **Apple Silicon macOS**, with Rust and Cargo. macOS-specific CoreMIDI code supports device discovery and safe LC6000 input/output pairing.

- Push controls and display have been tested on hardware. Keep the Push power adapter connected in addition to USB.
- LC6000 support has automated and virtual-device tests; physical two-unit validation is still required.
- Jog scratching, the LC6000 jog LCD, needle strip, and extra pad modes are **not implemented**.
- Push Eject uses an optional application MIDI mapping and is **not confirmed working**.
- Other operating systems have not been validated.

## Quick start

```sh
git clone https://github.com/gbasile17/syndicate-ctrl.git
cd syndicate-ctrl
cargo build --release
./target/release/synctl ports
```

### Configure Syndicate

1. Set OSC input to UDP port **9090**.
2. Set the OSC address root to **`/Syndicate`**.
3. Enable OSC feedback to **`127.0.0.1:9096`**.
4. Select **Toggle All** feedback subscriptions for initial testing, then save and close settings.
5. Set **General → Browser Mode → Control Mode** for hardware browser navigation.

Network settings are in [`config/default.toml`](config/default.toml). To use a private configuration:

```sh
cp config/default.toml config/local.toml
cargo run -- --config config/local.toml run
```

`config/local.toml` is ignored by Git. Keep only one bridge or feedback listener running on the configured feedback port.

### Start the bridge

```sh
cargo run -- run
# Or use the compiled executable:
./target/release/synctl run
```

This enables **live control**. Button presses can change playback, create cues, load tracks, and change mixer or tempo settings.
The bridge can start before devices are connected. It waits and reconnects automatically. Press **Ctrl-C** to stop.

Open **[the local status page](http://127.0.0.1:9097/)** to check connections, control readiness, deck state, and recovery events.

```sh
# Controls only, without the Push display or LEDs
cargo run -- bridge --port "Ableton Push 2 Live Port" --live

# Use a different status port, or 0 to disable the web UI
cargo run -- run --status-port 9098
```

## Push 2 layout

Each deck uses two pad rows, from Deck 1 at the top to Deck 4 at the bottom.

| Row | Left to right |
| --- | --- |
| Cue row | Cue 1–8 |
| Performance row | Play/Pause · Loop · Loop ÷2 · Loop ×2 · Back 1 bar · Forward 1 bar · Master · Sync |

The eight main encoders form four **tempo / volume** pairs. Tap Tempo selects the browser folder pane; Metronome selects the track pane. The detented browser dial moves the selection.

See the [control and operations guide](docs/control-guide.md) for cue behavior, loading, LEDs, configuration, and limitations.

## LC6000 controllers

Two discovery slots are enabled by default. Connect each LC6000 to the computer's USB system, not to a standalone player.

- Press **Shift + Slip**, then **pad 1–4**, to choose any deck independently.
- Held controls are released on the old deck before switching.
- The pitch fader uses pickup and respects the application's tempo lock.
- The status page shows each controller's deck assignment and MIDI input ID.
- Initial automatic assignments are Decks 1 and 2. Runtime selections survive reconnection, but are not saved across bridge restarts.

Use `cargo run -- ports` to inspect endpoint IDs. Explicit input/output ID configuration can preserve physical-unit identity across restarts.
Set top-level `lc6000 = []` in the configuration to disable LC6000 discovery.

See [LC6000 setup and mappings](docs/control-guide.md#two-lc6000-prime-controllers) and [protocol research](docs/lc6000-research.md).

## Recovery and safety

MIDI discovery, display output, and LED output retry independently, with delays capped at five seconds.
Eight seconds without application feedback clears control state. Controls resume only after required transport feedback synchronizes.

The bridge does not deliberately replay failed actions or send a general Stop during recovery. It attempts to release held cues once at a detected loss boundary.
**UDP cannot guarantee delivery**, and a short application restart may not be identifiable. Check playback after an interruption.

The status server binds only to **127.0.0.1** and exposes no playback or restart controls. It does not require an external web service.

## Development and tests

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```

Opt-in macOS tests use temporary virtual MIDI endpoints and isolated UDP ports:

```sh
cargo test discovers_external_source_after_startup -- --ignored --nocapture
cargo test virtual_midi_disconnect_and_reconnect -- --ignored --nocapture
cargo test bridge_survives_application_restart -- --ignored --nocapture
cargo test two_devices_select_decks -- --ignored --nocapture
```

Main implementation areas:

| Files | Responsibility |
| --- | --- |
| `src/bridge.rs`, `src/input_link.rs`, `src/recovery.rs` | Runtime, device discovery, and recovery |
| `src/controller.rs`, `src/browser.rs` | Push input mapping |
| `src/lc6000.rs`, `src/lc6000_link.rs` | LC6000 mapping, deck selection, and paired outputs |
| `src/feedback.rs` | Application state from OSC |
| `src/display.rs`, `src/pad_leds.rs` | Push presentation |
| `src/status.rs`, `assets/status.html` | Local status dashboard |

## Documentation

- [Control and operations guide](docs/control-guide.md)
- [LC6000 protocol research](docs/lc6000-research.md)
- [Architecture](docs/design.md)
- [Syndicate user guide](https://untitledaudiosyndicate.com/user-guide/index.html)

## License

See [LICENSE](LICENSE).
