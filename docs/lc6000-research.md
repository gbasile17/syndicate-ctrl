# LC6000 implementation references

Reviewed before implementation:

- Denon DJ LC6000 PRIME MIDI Specification v1.0, 9 pages: https://cdn.inmusicbrands.com/denondj/lc6000/LC6000-PRIME-MIDI-Specification-v1.0.pdf
- Denon FAQ (deck selection): https://support.denondj.com/en/support/solutions/articles/69000809994-denon-dj-lc6000-prime-frequently-asked-questions
- Current Syndicate OSC API: https://untitledaudiosyndicate.com/user-guide/index.html#c14
- Independent comparison only, not copied code: https://github.com/schmic/mixxx-denon-lc6000

## Verified protocol

All documented controls use MIDI channel 1. Buttons use note-on/off (also accept note-on velocity zero).
Shift is note 0x1A, Slip is 0x17. Denon describes Shift+Slip followed by pad 1–4 for software deck selection.
Pads are notes 0x20–0x27. There is no documented separate deck-selector MIDI event.
Select encoder is CC 0x06 and loop encoder CC 0x03, signed seven-bit relative values.
Pitch is CC 0x08 MSB + CC 0x28 LSB, 14-bit absolute. The independent mapping processes MSB before LSB and reverses the physical direction; validate direction on hardware.
LED notes match button notes; 0 off, 1 dim, 2–127 full. Pad and platter-ring LEDs use the documented 0–63 color table.
The jog LCD requires SysEx, but its protocol is not provided in the public MIDI document. No speculative SysEx is sent.
The official jog pair (0x37/0x36) differs from the independent mapping's unused pair. Do not infer scratching support from the third-party mapping.

## Application mapping limits

Syndicate has PlayPause, Cue hold, HotCue press/release, Loop, LoopIn/LoopOut, SkipBarBack/Forward, TempoSlider, TempoSync/TempoMaster and PhaseMinus/Plus holds.
TempoSlider is -1 to +1, zero native tempo. It is disabled for synced followers; respect TempoSliderEnabled feedback.
LoopIn/LoopOut set loop points when inactive, and halve/double when active. The loop encoder resizes only active loops.
Browser Left/Right select panes; Up/Down navigate; L1–L4 load. Loading is guarded against confirmed playing/pending decks.
No documented scratch-position/velocity API exists. Jog, touch strip, censor, slip, vinyl, key lock and extra pad modes remain unassigned in the initial mapping.
Deck selection must release held controls against the original deck, swallow their later physical releases, reset pitch pickup, and refresh LEDs.
Device identity uses endpoint IDs. On macOS, auto LED pairing requires a unique destination on the same CoreMIDI entity/device; names alone are not sufficient for identical units.

## Hardware verification required

No LC6000 was connected during initial implementation. Confirm actual MIDI port IDs, Shift+Slip event order, pitch direction and byte order, LED colors, two-unit routing, reconnect behavior, and cue behavior.
