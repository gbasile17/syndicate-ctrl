# synctl control and operations guide

Rust controller bridge for Ableton Push 2 and AUTO/PILOT/Syndicate on Apple Silicon macOS.
The architecture is described in [`design.md`](design.md). Hardware controls remain a prototype until the live tests below pass.

## Build and test

```sh
source "$HOME/.cargo/env"
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
```

## Application setup

1. Connect Push 2 by USB and keep its power adapter connected. This setup has shown USB display errors without external power.
2. Close Live or other applications that control Push 2.
3. In the app, set OSC input to port `9090`.
4. In **Settings → OSC FEEDBACK**, set DEST IP to `127.0.0.1` and PORT to `9096`.
5. Enable Item Info, Playing, PlayPending, BPM, Progress, Cues, CuePress, CuePass, Loop, LoopInfo, Sync, Header/BPM, and Mixer Volume. **Toggle All** is suitable for testing.
6. Close Settings and save.
7. Match `address_root` in `config/default.toml` to the app. This system uses `/Syndicate`; AUTO/PILOT normally uses `/AutoPilot`.

The default network addresses are local. Use `--config PATH` before the subcommand for another configuration.

## Run the controller

Stop any separate `display`, `bridge`, or `listen` processes first. Only one process can own the feedback port.

```sh
cargo run -- run
```

**This enables live pad control. Pad presses can change playback, cue assignments, loops, paused position, sync, and master selection.**
It also updates the display and all 64 pad LEDs. It does not start playback or change modes merely by starting.
Use `--seconds 10` for a bounded run. Ctrl-C stops.

Both MIDI ports default to `Ableton Push 2 Live Port`. Override them when necessary:

```sh
cargo run -- run --port "EXACT INPUT NAME" --output-port "EXACT OUTPUT NAME"
```

The input/control loop owns OSC feedback. A separate presentation thread owns USB rendering and MIDI LED output.
A bounded snapshot channel prevents display I/O from blocking input processing. Obsolete visual updates can be dropped.
State resends occur every three seconds. Eight seconds without feedback clears state and blocks controls until transport feedback synchronizes again.

### Local status UI

Open **http://127.0.0.1:9097/** while `run` or `bridge` is running.
The small read-only dashboard shows:

- Push MIDI, USB display, pad LEDs, application feedback, and optional eject MIDI status.
- Whether controls are ready, feedback age, uptime, and MIDI connection generation.
- Four deck titles, playback states, and BPM values received from the app.
- The last 40 connection/status changes, including output error details.

The page refreshes every second. It marks cached cards as stale if the bridge stops or the control loop stops reporting.
Controls-only mode explicitly shows display and LEDs as disabled, rather than failed.
Eject port availability does not confirm the application's MIDI mapping.

The server binds only to IPv4 loopback. It accepts read-only GET requests and has no playback or restart endpoints.
Status reporting uses nonblocking updates; HTTP requests cannot wait inside the MIDI control path.
Request size/time limits bound the status worker. A busy status port prints a warning but does not stop the bridge.
The page uses no external scripts, fonts, or services. Deck titles are displayed as text, not HTML.

```sh
cargo run -- run --status-port 9097
cargo run -- run --status-port 0       # disable the web UI
```

The same option is available on `bridge`. `/api/status` provides the read-only JSON snapshot.

### Automatic recovery

The live `run` and controls-only `bridge` commands remain running through ordinary application and device outages:

- **Push MIDI:** starts even with the Push absent. Retries exact-name discovery after 1, 2, 4, then 5 seconds maximum. Duplicate matching ports are not selected arbitrarily. On macOS, input and presentation threads service CoreMIDI run-loop events so newly connected devices appear without restarting.
- **Device loss:** checks port identity every second. If Active Sensing has been observed, two seconds without it also triggers reconnection. Queue overflow or callback failure starts a new connection generation.
- **USB display:** open/write errors close the failed handle and retry independently. MIDI control remains active if its port is healthy.
- **LED output:** retries separately from USB. Reconnection restores the palette and complete LED state. MIDI input reconnection forces presentation handles to reopen.
- **Syndicate:** unconnected UDP sends avoid persistent connection-refused errors. Resend probes continue while the app is unavailable. Failed commands are discarded, never queued for a later app session.
- **Feedback:** after a timeout or input reconnection, controls wait for Loaded feedback on all four decks and Playing/PlayPending on loaded decks. Enable Item Info, Playing, and PlayPending for all decks.
- **Optional MIDI eject:** failure does not stop other controls. Output creation is retried; requests made while unavailable are discarded.

Recovery clears pad/button holds, browser selection, pending volume/tempo turns, and eject holds. Select a browser pane again after recovery.
Input received while waiting for synchronization is discarded. Release and press controls again after recovery; no old press is replayed.
At a detected loss boundary, synctl attempts one release for each cue it held. These releases are not retained for replay on recovery.
It does not send a general Stop, change app modes, or eject a track as part of recovery.

**Limits:** UDP has no delivery guarantee or application-session identifier. An outage can take eight seconds to detect, and a shorter restart may not be identifiable.
If a cue release is lost, verify playback manually. Reconnection cannot correct persistent USB faults or a competing application that owns the device.
Initial feedback-port conflicts and invalid configuration remain explicit startup errors. Standalone diagnostic `display` and `monitor` commands are not supervised.

### Recovery tests

`cargo test` includes retry timing, state reset, command transport, and output failure tests.
These additional opt-in tests use temporary virtual MIDI sources and isolated UDP ports, not the physical Push or Syndicate:

```sh
cargo test virtual_midi_disconnect_and_reconnect -- --ignored --nocapture
cargo test discovers_external_source_after_startup -- --ignored --nocapture
cargo test bridge_survives_application_restart -- --ignored --nocapture
```

Hardware validation: test while not performing. Disconnect/reconnect the Push, then restart Syndicate with the bridge left running.
Check that controls resume after synchronization, old actions do not replay, and the display and LEDs return.
Keep the Push power adapter connected during normal use.

## Two LC6000 PRIME controllers

synctl supports up to two LC6000 PRIME units alongside the Push. The Push mapping is unchanged.
Connect the LC6000 units by USB to the computer, not to a standalone player. Close other software that maps their MIDI ports.
The default configuration enables two auto-discovery slots. No LC6000 needs to be connected when the bridge starts.

### Select any deck

On either controller, press **Shift + Slip**, then press **pad 1, 2, 3, or 4** to select that deck.
The first four pads flash in selection mode. Shift + Slip again cancels selection.
Selection does not fire a hot cue. Each unit has its own assignment; it is not restricted to a 1/3 or 2/4 pair.
The jog ring uses a fixed color for the selected deck. The local status UI shows the deck number and input endpoint ID.
Held cues and pitch-bend buttons are released against the old deck before switching. Their later physical releases do not affect the new deck.
Tempo pickup resets on every deck change. Assignments survive device and application reconnection within the same bridge process.

### Initial mappings

| LC6000 control | Syndicate action |
| --- | --- |
| Play/Pause | PlayPause on selected deck |
| Cue | Native Cue press/release |
| Pads 1–8 | Hot cues, using the same paused-momentary / playing-latched policy as Push |
| Beat Jump − / + | Back / forward one bar |
| Loop In / Out | Native loop points; halve / double when looping |
| Auto Loop knob press | Toggle app's default loop |
| Auto Loop knob turn | Halve / double an active loop |
| Sync / Master | TempoSync / TempoMaster |
| Pitch − / + | Hold PhaseMinus / PhasePlus; release resets the hold |
| Pitch fader | TempoSlider, with 14-bit decoding and pickup |
| Back / Forward | Browser folder pane / track pane |
| Select knob turn | Browser up/down; reasserts that controller's pane |
| Select knob press | Load selected browser item onto selected deck; blocked while playing or pending |

Fader changes wait for matching feedback and discard queued changes after 500 ms without confirmation.
External slider changes re-arm pickup. Synced followers remain locked. Enable TempoSlider and TempoSliderEnabled feedback.
Loop, playback, sync and populated-cue LEDs follow application feedback. Master ownership has no verified feedback, so its LED is not claimed as confirmed.
Cue pad colors identify the selected deck in this first implementation; they do not reproduce the app's individual cue colors.

**Not mapped yet:** scratching/jog motion, jog LCD, needle strip, track-skip buttons, censor, vinyl, standalone slip, key lock, roll/slicer/loop pad modes, and parameter buttons.
Unsupported controls do not send speculative commands. The app has no documented scratch-position API; the public LC6000 specification omits the jog LCD protocol.

### Identity and configuration

Auto-discovery selects distinct input endpoint IDs and keeps those IDs for the lifetime of the bridge, including reconnects.
Initial auto-assignment is Deck 1 and Deck 2; it does not imply physical left/right identity. Use the deck selector to choose any deck.
To preserve a physical unit's slot across bridge restarts, run `synctl ports` and pin its displayed endpoint IDs:

```toml
# Optional overrides in config/default.toml; replace example IDs with actual IDs.
[[lc6000]]
initial_deck = 1
input_id = "ACTUAL_FIRST_INPUT_ID"
output_id = "ACTUAL_FIRST_OUTPUT_ID"

[[lc6000]]
initial_deck = 2
input_id = "ACTUAL_SECOND_INPUT_ID"
output_id = "ACTUAL_SECOND_OUTPUT_ID"
```

On macOS, automatic LED pairing requires a unique output on the same CoreMIDI entity/device as the input.
It never pairs duplicate controller names arbitrarily. Configure `output_id` if automatic pairing is ambiguous.
Set top-level `lc6000 = []` to disable discovery. Non-macOS output pairing requires explicit output IDs.
The default initial assignments apply on process restart; the most recent runtime deck selections are not saved to disk.
Each controller reconnects independently. MIDI output runs on separate workers so it cannot block Push input.
LC6000 controls can work while Push is absent. Dry-run mode sends no LC6000 LED output.

**Hardware validation is required:** test both controllers, selector behavior, pitch direction/byte order, LED colors, and reconnects before performance use.
See [research and protocol boundaries](lc6000-research.md). Avoid simultaneous held cue gestures from multiple devices on the same deck until that interaction is validated.

## Library navigation

Set **Settings → General → Browser Mode → Control Mode** in the application.

| Push 2 control | Function |
| --- | --- |
| Detented Tempo dial (far left) | Move through the selected pane; clockwise = next item, counterclockwise = previous item |
| Tap Tempo button below the dial | Select the playlist/folder pane |
| Metronome button below the dial | Select the track pane |

Select a pane before turning the dial. One encoder step sends one navigation trigger, without added acceleration.
Accumulated encoder messages preserve their step count. Pane focus is reasserted before each group of steps, so mouse focus changes do not change the requested destination.
The buttons send no tempo or metronome commands in synctl.

The requested pane's button lights white. The display also shows `BROWSE: LISTS` or `BROWSE: TRACKS`.
These indicators show the controller's last request, not confirmed browser focus; the app does not publish that feedback.
Selecting a playlist updates the track pane automatically. No Enter/Open command is sent, and Shift combinations remain unassigned.
The lower screen buttons now provide per-deck Load controls, as described below. Select/Headphone controls above the screen are still pending.

## Per-deck volume encoders

The eight encoders directly above the screen form four deck pairs. Use the **right encoder of each pair** for volume:

| Main encoder, left to right | Volume target |
| --- | --- |
| 2 | Deck 1 / mixer channel 1 |
| 4 | Deck 2 / mixer channel 2 |
| 6 | Deck 3 / mixer channel 3 |
| 8 | Deck 4 / mixer channel 4 |

The left encoder in each pair controls deck tempo. The separate far-right Master dial still controls master BPM.
Clockwise raises volume; counterclockwise lowers it. There is no extra acceleration.
The default `volume_step = 0.005` changes the normalized fader by 0.5% per encoder step, about 0.3 dB across the documented −60 to 0 dB range.
Adjust `volume_step` in `config/default.toml` between 0.001 and 0.1 if needed.

Enable **Mixer → Volume** OSC feedback for all four channels. Unknown values block adjustment until feedback arrives.
Each display column shows its received channel volume in dB. Mouse changes are followed; track unloads do not reset mixer volume.
Commands use `Mixer/CH{n}/Volume`, clamped to 0–1. The app can ignore them when a fader is locked.
Turns accumulate independently per channel while awaiting feedback. An external value change cancels that channel's queued turns.
Unconfirmed changes time out after 500 ms and discard queued turns, rather than accumulating a large hidden jump.

## Per-deck tempo encoders

Use main encoders **1, 3, 5, and 7** for Decks 1–4. Clockwise raises tempo; counterclockwise lowers it.
The right encoder in each pair still controls volume.

Enable **TempoSlider**, **TempoSliderEnabled**, and **BPM** in OSC feedback.
These controls adjust `Deck/{n}/TempoSlider` by 0.005 per encoder step, within −1 to +1. Zero is native tempo.
The application's pitch-range setting determines the BPM change per step; this is not a fixed 0.1 BPM adjustment.
The display follows the application's current BPM feedback.

Empty decks, unknown feedback, and disabled faders block changes. synctl does not disable Sync or claim tempo-master ownership.
A synced follower stays locked. Turning a tempo-master deck's knob can change the shared tempo and its synced followers.
Each deck waits for slider feedback before sending queued turns. External changes, track changes, feedback loss, or a 500 ms timeout cancel pending turns.

## Master BPM dial

The dedicated far-right **Master** encoder controls master BPM. This is not the eighth encoder above the display.
Clockwise increases tempo; counterclockwise decreases it. The default increment is **0.1 BPM per encoder step**, without added acceleration.
Set `master_bpm_step` in `config/default.toml` to adjust sensitivity (0.01–10 BPM per step).

Enable **Header/BPM** feedback in the app. The master BPM appears in the upper-right area of the Push display.
Commands use `/Header/BPM` under the configured root and stay within the documented 20–999 BPM range.
**The app's header must own the clock.** A deck, another machine, or a DAW owning the clock can prevent these commands from taking effect.
synctl does not automatically change ownership; use the app's header MASTER control when needed.

Turns accumulate while an earlier change waits for BPM feedback. If no matching confirmation arrives within 500 ms, queued turns are discarded.
An external BPM change also cancels pending turns, rather than overwriting the new tempo. The display always shows received BPM, not an assumed result.

## Lower screen buttons: Load and Eject

The eight buttons below the screen form four deck pairs, left to right:

| Button | Function |
| --- | --- |
| 1 / 2 | Deck 1 Load / Eject |
| 3 / 4 | Deck 2 Load / Eject |
| 5 / 6 | Deck 3 Load / Eject |
| 7 / 8 | Deck 4 Load / Eject |

Load acts once on press and uses the documented `Browser/L1`–`L4` commands. Release does nothing.
The app remains responsible for protection against loading over a playing deck.
Load buttons light dim blue when deck feedback is known; the display labels their positions.

**Eject uses MIDI mapping.** The installed app exposes Deck 1–4 / eject in its MIDI mapping catalogue, but a general track-eject OSC route remains unconfirmed.
The project configuration enables `eject_midi = true`. synctl creates the virtual source **synctl Control** on macOS.
It uses a fixed CoreMIDI unique ID so assignments can survive synctl restarts. A second instance cannot create the same endpoint.

One-time setup in the application:

1. Keep synctl running. Open **Settings → MIDI → Inputs**, refresh, and enable **synctl Control**. Save settings.
2. Keep the physical **Ableton Push 2 Live/User** inputs disabled in the app while learning. synctl already handles that hardware; learning the physical button would bypass the hold protection.
3. Enter **MAPPING**, choose **Deck 1 → eject**, add an assignment, and select **LEARN**.
4. With a track loaded, hold the corresponding Push 2 Eject button for one second, then release it.
5. Confirm that the learned input is **synctl Control, channel 16, CC 80**.
6. Repeat for Decks 2–4, using CC **81, 82, 83** respectively. Save the mapping profile and return to Perform.

The MIDI trigger sends value 127, followed by 0 after 30 ms. Sending is nonblocking and releases are attempted during shutdown.
No eject MIDI is sent merely by starting synctl. A MIDI send confirms transport only; the app must have its input enabled and mapped.
For a future verified native OSC route, an optional `eject_addresses` array of four full paths overrides MIDI. These addresses are used verbatim with integer argument 1.
Setting `eject_midi = false` with no OSC addresses disables Eject entirely.

After mapping, hold Eject for at least one second, then release to send the command.
Short presses do nothing. Holding alone never sends eject, so disconnecting the controller does not complete the operation.
Unloading, a title/artist change, feedback loss, or pressing the same deck's Load button cancels the hold.
The app remains responsible for any eject confirmation or playback protection.
LEDs: red = loaded; amber = holding; white = ready to release. Disabled or empty-deck eject buttons stay dark.
The display shows `EJECT --` when neither MIDI eject nor OSC routes are configured. LEDs cannot confirm whether an application MIDI mapping exists.

## Pad layout

Deck 1 uses the top two rows. Deck 4 uses the bottom two rows.
Each deck's upper row has eight hot cues. Cues send press and release events to the application.
The first cue press selects native momentary mode when paused, or normal hot-cue mode when playing, and disables cue slip.
Paused cues preview only while held. Playing cues jump without stopping on release.
Overlapping held pads keep the first press's mode. Releases and shutdown send HotCue release events, not PlayPause commands.
Cue presses require loaded, Playing, and PlayPending feedback, with no pending start.
These mode commands change the application's per-deck settings and are not restored on shutdown.
The guide guarantees play-while-held but does not specify return position; verify release-and-return behavior on hardware.

Each deck's lower row has these controls, from left to right:

| Pad | Action | Behavior |
| --- | --- | --- |
| 1 | Play/Pause | Toggle playback on press |
| 2 | Loop | Toggle the default-length loop on/off. Set the app's Default Loop to 1 bar. |
| 3 | Loop ÷2 | Halve an active loop; ignored when no active loop is confirmed |
| 4 | Loop ×2 | Double an active loop; ignored when no active loop is confirmed |
| 5 | Seek back | Skip exactly one bar backward, paused or playing. |
| 6 | Seek forward | Skip exactly one bar forward, paused or playing. |
| 7 | Master | Send the application's TempoMaster trigger |
| 8 | Sync | Send the application's TempoSync trigger |

All performance controls act only on a new press, not on release or duplicate Note On messages.
Controls 2–8 require loaded-deck feedback. Loop controls also require known loop state.
Set **Settings → Playback → Default Loop** to **1 bar** in the application.
The documented OSC `Loop` command toggles this default-length loop; it does not accept a length argument.
synctl does not change that application setting or implement manual IN/OUT on this pad.
Loop ÷2 and ×2 still resize the active loop.

Seeking uses `SkipBarBack` and `SkipBarForward`, which the app documents as exactly one bar (four beats).
It does not send play commands or change slip/reverse modes. Track boundaries and active-loop constraints remain controlled by the app.
Both keys work while paused or playing. They require known playback state and PlayPending=false; pending starts block both keys.

Slip and Reverse 2x are not mapped to performance pads. Cue presses disable cue slip; startup and shutdown do not reset modes.

### State and LED meaning

- Hot cues use the application's assigned cue colors. Unknown or empty cues stay dark.
- CuePress feedback adds a lighter tint while held.
- While playing, CuePass feedback selects the audible cue section's pad. It blinks in its assigned color twice per second.
- Pause restores a steady color. Before the first cue, or before CuePass feedback arrives, no cue blinks.
- Held-pad highlighting takes priority over blinking. Blinking runs independently of OSC message timing and is not beat-synchronized.
- Play/Pause: green = playing; red = paused/stopped; amber = start pending. Empty decks remain dark.
- Loop: blue = inactive; purple = confirmed active loop. Empty or unknown decks remain dark.
- Loop ÷2 and ×2 form a warm-gold pair when an active loop is confirmed. Otherwise they stay dark.
- Seek back/forward: blue while paused or playing; dark while waiting for a start or lacking playback feedback.
- Master: amber means a local master request, **not confirmed master ownership**.
- Sync: green = confirmed enabled; dim blue = available/off/unknown.

The installed app does not currently send master ownership in the observed feedback. The master LED shows a local request only.

The dashboard shows title, artist, BPM, key, channel volume, playback state, loop/sync state, progress, and cue colors.
Unsupported text characters appear as `?`. Rendering is capped at 20 FPS, with a one-second static refresh to prevent USB display blanking.
Matching RGB values does not guarantee identical visual appearance on the Mac and Push LEDs, especially on USB power.

## Diagnostics

List exact MIDI port names:

```sh
cargo run -- ports
```

Read-only monitor:

```sh
cargo run -- monitor --port "Ableton Push 2 Live Port"
```

Explicit two-second bottom-left LED test:

```sh
cargo run -- led --port "Ableton Push 2 Live Port" --note 36 --color 127
```

Feedback-only dashboard, without pad input control:

```sh
cargo run -- display --led-port "Ableton Push 2 Live Port"
```

Omit `--led-port` for display only. This diagnostic does not use the live runner's feedback-loss detection.
Do not run it alongside `run` or `bridge`; they also own port 9096.

Headless control:

```sh
cargo run -- bridge --port "Ableton Push 2 Live Port" --live
```

Omit `--live` for dry-run. Dry-run emits no OSC commands, including no automatic resend request.
Press RESEND STATE in the application to populate feedback before testing dry-run controls.

Standalone feedback logger (stop other feedback owners first):

```sh
cargo run -- listen
```

Explicit integer OSC command:

```sh
cargo run -- send /Syndicate/Feedback/Resend 1
```

`send` uses the full address supplied. It does not substitute the configured root.

## Palette protocol and cleanup

AUTO/PILOT documents `/ColorPalette` as `int slot (1–8), int R, int G, int B` under the selected root.
Syndicate sends all eight colors as eight OSC arrays in one message. Both formats are supported.
`Deck/{n}/Cues` supplies eight pairs of color index (0–8) and name. The cue color index, not the cue number, selects the RGB color.
ColorPalette is always sent on resend and palette changes; it is not a subscription.

synctl reserves hardware palette entries 16–30 and 32–39. These are runtime palette changes, not calibration changes.
On orderly exit it attempts to release held cues and clear the display, all pads, browser button LEDs, and lower-screen button LEDs. Previous palette and LED states are not restored.
Restart the other controller application or power-cycle Push 2 before reusing those slots.
UDP loss, forced termination, or disconnection can prevent cue-release or LED cleanup.
A lost CuePress release can leave its highlight active until another release, cue removal, unload, or restart.

## Remaining work

- Live validation of all performance-row controls, including one-bar default-loop behavior and paused seeking
- Physical-device recovery soak tests and complete state reconciliation for modes without feedback
- Live validation of per-deck volume direction, sensitivity, and mouse-to-hardware synchronization
- Validate learned MIDI eject on all decks and after a synctl restart; native track-eject OSC remains unconfirmed
- Upper-screen Select/Headphone controls, scene buttons, encoder banks, and touch strip
- Latency measurements, long-running tests, and broader character support

Sources: [AUTO/PILOT user guide](https://autopilot.audio/user-guide/index.html#c14-10), [Ableton Push 2 MIDI/display specification](https://github.com/Ableton/push-interface/blob/main/doc/AbletonPush2MIDIDisplayInterface.asc).
