# Adding a controller module

Controller modules are compiled into `synctl`. No dynamic plugin loader or scripting runtime is required.

## Start with the working example

Read [`src/devices/simple_midi.rs`](../src/devices/simple_midi.rs). It maps two configurable channel-one notes:

- Note 60: Play/Pause on the configured deck.
- Note 61: hold the application's native Cue button.

The module does not open MIDI ports, create threads, send OSC, or implement reconnect loops.
It is disabled unless explicitly configured. Use [the example configuration](../examples/controllers/simple-midi.toml) only with a test MIDI source and a non-performance app session.

```sh
cargo run -- --config examples/controllers/simple-midi.toml bridge --port "Ableton Push 2 Live Port"
```

This command is a dry run. It still reads application feedback; use `--live` only when ready to send commands.
Change `input_name` to the exact source shown by `synctl ports`. Do not map the same input directly in Syndicate as well.

## Files to add or edit

1. Add `src/devices/my_controller.rs` (or a module directory for a larger protocol).
2. Declare it in `src/devices/mod.rs`.
3. Add its factory to the `MODULES` table in `src/devices/registry.rs`.
4. Add mapping documentation and tests.

Do **not** edit `bridge.rs`, `input_link.rs`, the HTTP server, or output recovery just to register a MIDI controller.

## Driver contract

The `Driver` trait has these hooks:

| Hook | Responsibility |
| --- | --- |
| `observe(context)` | Import authoritative feedback before handling input. Preserve device-local intent separately. |
| `snapshot(context)` | Return an optional device-local display overlay; defaults to the shared app state. |
| `input(bytes, context)` | Decode one accepted MIDI message and return semantic actions. |
| `poll(context)` | Observe authoritative state, confirm pending values, and handle bounded time-based work. |
| `reset(reason)` | Clear gestures and queues. Return only release actions for controls this driver held. |
| `feedback(context)` | Return the complete current short-MIDI LED frame. |
| `detail()` | Return a concise status description, such as selected deck and mode. |

`Context` contains read-only app state, an action-readiness flag, a monotonic time, and a common blink phase.
Never sleep, perform file/network I/O, enumerate devices, or create a thread inside these hooks.

The runtime owns:

- Exact-name or substring discovery and endpoint ID binding.
- Cross-device input claims, bounded queues, active sensing, and reconnect generations.
- Readiness transitions and suppression of actions received during recovery.
- Filtering reset output to release-only actions.
- Nonblocking status publication and independent LED output workers.
- Dry-run suppression of MIDI output.

Input is still delivered with `ready=false` so a module can track physical releases or local deck selection. Actions returned in that state are discarded.
Do not queue those actions for later. `poll` also receives `ready=false` during a reset transition.

## Registration and configuration

A factory returns a `Registration`: status key and label, MIDI input profile, optional input/output endpoint IDs, optional output matcher, and a boxed driver.
Status keys must be unique. Explicit endpoint IDs must not be shared between modules.

`InputProfile` contains a port matcher, a MIDI decoder function, and an automatic-binding policy.
The decoder executes in the MIDI callback: it must be fast, nonblocking, and allocation-free.
Current frames are three-byte MIDI messages. Support for arbitrary-length SysEx input requires extending the transport contract rather than hiding buffers inside a callback.

New controllers use the existing configuration schema:

```toml
[[controllers]]
driver = "my-controller"
input_name = "Exact MIDI source name"
initial_deck = 1
# input_id = "optional endpoint ID"
# output_id = "optional endpoint ID"

[controllers.options]
# Driver-specific options, parsed and validated by the factory.
```

Use a typed options struct with `#[serde(deny_unknown_fields)]`. Reject unsupported or invalid options during startup.
Unknown driver names are startup errors, not silently ignored entries.

## Actions and shared controls

Use `devices::action::{Action, DeckId, Trigger, Hold}`. Deck IDs are checked when constructed. Typed actions centralize OSC route spelling and value validation.
The bridge applies the configured OSC root and sends commands; modules do not own sockets.

`Action::Legacy` is a compatibility boundary for existing mappings, not the recommended extension API. Add a typed action and tests when introducing a new application capability.
The existing Push mapping still uses the compatibility representation internally.

`devices::controls::Pickup` provides absolute-control pickup, authoritative feedback acknowledgement, latest-value queuing, external-change re-arming, and timeout discard.
MIDI byte assembly and physical direction remain protocol-specific.
Recreate pickup state when changing decks or track identity. Never carry an old target into a newly assigned deck.

## Output feedback

Return a complete frame of note-on or CC LED messages. Frames are limited to 512 unique status/control pairs, with seven-bit data bytes.
The shared output layer validates the frame before sending, computes changes by control address, and clears LEDs removed from the frame.
On reconnect, it sends the full frame again. Do not depend on delta-only frames from your driver.

Without `output_id`, macOS pairing requires a unique destination on the same CoreMIDI entity/device as the input.
Never choose an arbitrary same-named output when two identical controllers are present.

USB displays and other nonstandard outputs use an optional `Service` attached to the registration. The runtime calls it with a `ServiceFrame`, bounded local action requests, live/dry-run mode, and status access.
Keep blocking I/O on a service-owned worker. Services must retry independently and clean up their resources on drop.
The Push adapter uses this hook for its existing USB/LED worker and virtual eject MIDI output; the bridge contains no Push-specific output orchestration.

`Action::Local` represents non-OSC requests. These requests pass through the same readiness gates as other actions and are never accepted as reset cleanup.
They are passed only to the originating module's service, never serialized into OSC or queued across recovery. The current local request is MIDI eject.
New local actions need their own validation and dry-run tests; adding an unrestricted byte-send escape hatch is not recommended.

## Required safety tests

Use the pattern in `devices/runtime_tests.rs` and the example module tests:

- Correct routing to all supported decks.
- Duplicate Note On events do not repeat toggles.
- Note On with velocity zero acts as release.
- Offline input is not replayed when feedback returns.
- Reset releases only previously held actions and is idempotent.
- Deck switching releases the old deck before adopting the new deck.
- Late physical releases cannot affect a newly selected deck.
- Pickup waits for feedback and resets on external changes, locks, timeouts, and deck changes.
- LED output restores completely after reconnect and clears removed controls.
- Multiple units keep independent identity and assignments.

Run:

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo test two_devices_select_decks -- --ignored --nocapture
cargo test bridge_survives_application_restart -- --ignored --nocapture
cargo test discovers_external_source_after_startup -- --ignored --nocapture
cargo test push_module_disconnect -- --ignored --nocapture
```

CoreMIDI integration tests create temporary virtual endpoints and isolated UDP sockets. Physical-device tests remain necessary before claiming hardware support.

## Built-in adapters and compatibility

The generic runtime handles the Push and optional controller modules. The existing `run`/`bridge` CLI registers the Push as its primary module through the registry, preserving port options and controls-only mode.
Device disconnection resets only that module. An application-session reset invalidates every module and attempts their held-control releases once.
The bridge owns OSC feedback parsing and command transport; it does not decode MIDI or manage device presentation workers.

The Push adapter reuses the tested `Controller` mapping and adds authoritative-state import plus device-local snapshots. Existing `Controller` tests remain in place, with adapter parity and recovery tests on top.
Some built-in mapping internals still construct legacy OSC messages. They are converted at the adapter boundary; new modules should use typed actions.
Arbitrary-length SysEx input and additional local output capabilities remain future extensions, not implicit promises of the current short-MIDI transport.
