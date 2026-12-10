//! LC6000 PRIME MIDI v1.0. See docs/lc6000-research.md for verified routes and limits.
use crate::{
    browser::relative_steps,
    feedback::{Deck, State},
};
use rosc::{OscMessage, OscType};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
fn command(deck: usize, path: &str, value: i32) -> OscMessage {
    OscMessage {
        addr: format!("/AutoPilot/Deck/{}/{path}", deck + 1),
        args: vec![OscType::Int(value)],
    }
}
fn browser(path: &str) -> OscMessage {
    OscMessage {
        addr: format!("/AutoPilot/Browser/{path}"),
        args: vec![OscType::Int(1)],
    }
}
fn hotcue(deck: usize, cue: u8, pressed: bool) -> OscMessage {
    OscMessage {
        addr: format!("/AutoPilot/Deck/{}/HotCue", deck + 1),
        args: vec![OscType::Int(cue.into()), OscType::Int(i32::from(pressed))],
    }
}

#[derive(Default)]
struct Pitch {
    msb: Option<(u8, Instant)>,
    physical: Option<f32>,
    acquired: bool,
    pending: Option<(f32, Instant)>,
    queued: Option<f32>,
    observed: Option<f32>,
    identity: Option<(String, String)>,
}
impl Pitch {
    fn observe(&mut self, deck: &Deck) {
        let identity = (deck.title.clone(), deck.artist.clone());
        if deck.loaded != Some(true)
            || deck.tempo_slider_enabled != Some(true)
            || deck.tempo_slider.is_none()
            || self.identity.as_ref().is_some_and(|old| *old != identity)
        {
            *self = Self::default();
        }
        if self.observed != deck.tempo_slider {
            if self.pending.is_some_and(|(target, _)| {
                deck.tempo_slider
                    .is_some_and(|v| (v - target).abs() < 0.0003)
            }) {
                self.pending = None;
            } else {
                self.acquired = false;
                self.pending = None;
                self.queued = None;
            }
        }
        self.observed = deck.tempo_slider;
        self.identity = Some(identity);
    }
    fn cc(&mut self, cc: u8, value: u8, deck: &Deck, now: Instant) {
        if cc == 8 {
            self.msb = Some((value, now));
            return;
        }
        let Some((msb, time)) = self.msb.take() else {
            return;
        };
        if now.duration_since(time) > Duration::from_millis(100) {
            return;
        }
        if deck.loaded != Some(true) || deck.tempo_slider_enabled != Some(true) {
            return;
        }
        let Some(target) = deck.tempo_slider else {
            return;
        };
        let raw = (u16::from(msb) << 7) | u16::from(value);
        // Center exactly at 8192. Public specification gives absolute data;
        // physical direction follows the independently documented mapping.
        let position = if raw <= 8192 {
            1.0 - f32::from(raw) / 8192.0
        } else {
            -(f32::from(raw) - 8192.0) / 8191.0
        };
        let previous = self.physical.replace(position);
        if !self.acquired {
            self.acquired = (position - target).abs() <= 0.01
                || previous.is_some_and(|p| (p - target) * (position - target) <= 0.0);
        }
        if self.acquired {
            self.queued = Some(position);
        }
    }
    fn poll(&mut self, deck: usize, now: Instant) -> Option<OscMessage> {
        if let Some((_, sent)) = self.pending {
            if now.duration_since(sent) >= Duration::from_millis(500) {
                self.pending = None;
                self.queued = None;
                self.acquired = false;
            }
            return None;
        }
        let target = self.queued.take()?;
        if self.observed.is_some_and(|v| (v - target).abs() < 0.0001) {
            return None;
        }
        self.pending = Some((target, now));
        Some(OscMessage {
            addr: format!("/AutoPilot/Deck/{}/TempoSlider", deck + 1),
            args: vec![OscType::Float(target)],
        })
    }
}

pub struct Control {
    pub deck: usize,
    pub selecting: bool,
    held: [bool; 128],
    releases: BTreeMap<u8, OscMessage>,
    pitch: Pitch,
    tracks: bool,
    track_identity: Option<(Option<bool>, String, String)>,
}
impl Control {
    pub fn new(deck: usize) -> Self {
        Self {
            deck,
            selecting: false,
            held: [false; 128],
            releases: BTreeMap::new(),
            pitch: Pitch::default(),
            tracks: true,
            track_identity: None,
        }
    }
    fn release_holds(&mut self) -> Vec<OscMessage> {
        std::mem::take(&mut self.releases).into_values().collect()
    }
    pub fn reset(&mut self) -> Vec<OscMessage> {
        let releases = self.release_holds();
        let deck = self.deck;
        *self = Self::new(deck);
        releases
    }
    pub fn observe(&mut self, state: &State) {
        let deck = &state.decks[self.deck];
        let identity = (deck.loaded, deck.title.clone(), deck.artist.clone());
        if self
            .track_identity
            .as_ref()
            .is_some_and(|old| *old != identity)
        {
            // Unload/replacement ends the old gesture. Do not release it into a new track.
            self.releases.clear();
            self.pitch = Pitch::default();
        }
        self.track_identity = Some(identity);
        self.pitch.observe(deck);
    }
    pub fn poll(&mut self, state: &State, ready: bool, now: Instant) -> Vec<OscMessage> {
        self.observe(state);
        if ready {
            self.pitch.poll(self.deck, now).into_iter().collect()
        } else {
            vec![]
        }
    }
    pub fn input(
        &mut self,
        bytes: [u8; 3],
        state: &State,
        ready: bool,
        now: Instant,
    ) -> Vec<OscMessage> {
        self.observe(state);
        let [status, number, value] = bytes;
        if value > 127 || number > 127 {
            return vec![];
        }
        if status == 0xb0 {
            if !ready || self.selecting {
                return vec![];
            }
            self.observe(state);
            let deck = &state.decks[self.deck];
            match number {
                8 | 40 => {
                    self.pitch.cc(number, value, deck, now);
                    return self.pitch.poll(self.deck, now).into_iter().collect();
                }
                6 => {
                    let steps = relative_steps(value).unwrap_or(0);
                    if steps == 0 {
                        return vec![];
                    }
                    let mut messages = vec![browser(if self.tracks { "Right" } else { "Left" })];
                    messages.extend(
                        (0..steps.unsigned_abs())
                            .map(|_| browser(if steps > 0 { "Down" } else { "Up" })),
                    );
                    return messages;
                }
                3 if deck.loaded == Some(true) && deck.loop_active == Some(true) => {
                    let steps = relative_steps(value).unwrap_or(0);
                    return (0..steps.unsigned_abs())
                        .map(|_| {
                            command(self.deck, if steps > 0 { "LoopOut" } else { "LoopIn" }, 1)
                        })
                        .collect();
                }
                _ => return vec![],
            }
        }
        if !matches!(status, 0x80 | 0x90) {
            return vec![];
        }
        let pressed = status == 0x90 && value != 0;
        if self.held[number as usize] == pressed {
            return vec![];
        }
        self.held[number as usize] = pressed;
        if !pressed {
            return self.releases.remove(&number).into_iter().collect();
        }
        if (number == 0x17 && self.held[0x1a]) || (number == 0x1a && self.held[0x17]) {
            self.selecting = !self.selecting;
            self.pitch = Pitch::default();
            return self.release_holds();
        }
        if self.selecting {
            if (0x20..=0x23).contains(&number) {
                let releases = self.release_holds();
                self.deck = usize::from(number - 0x20);
                self.track_identity = None;
                self.selecting = false;
                self.pitch = Pitch::default();
                return releases;
            }
            return vec![];
        }
        if !ready {
            return vec![];
        }
        if number == 0x10 || number == 0x11 {
            self.tracks = number == 0x11;
            return vec![browser(if self.tracks { "Right" } else { "Left" })];
        }
        let deck = &state.decks[self.deck];
        if number == 0x12 {
            if deck.loaded == Some(false)
                || (deck.loaded == Some(true)
                    && deck.playing == Some(false)
                    && deck.play_pending == Some(false))
            {
                return vec![browser(&format!("L{}", self.deck + 1))];
            }
            return vec![];
        }
        if deck.loaded != Some(true) || deck.playing.is_none() || deck.play_pending != Some(false) {
            return vec![];
        }
        match number {
            1 => vec![command(self.deck, "PlayPause", 1)],
            2 | 0x18 | 0x19 => {
                let path = match number {
                    2 => "Cue",
                    0x18 => "PhaseMinus",
                    _ => "PhasePlus",
                };
                self.releases.insert(number, command(self.deck, path, 0));
                vec![command(self.deck, path, 1)]
            }
            3 => vec![command(self.deck, "SkipBarBack", 1)],
            4 => vec![command(self.deck, "SkipBarForward", 1)],
            8 => vec![command(self.deck, "LoopIn", 1)],
            9 => vec![command(self.deck, "LoopOut", 1)],
            0x0a => vec![command(self.deck, "Loop", 1)],
            0x14 => vec![command(self.deck, "TempoSync", 1)],
            0x15 => vec![command(self.deck, "TempoMaster", 1)],
            0x20..=0x27 => {
                let cue = number - 0x20 + 1;
                let mut messages = vec![];
                if !self.releases.keys().any(|n| (0x20..=0x27).contains(n)) {
                    messages.push(command(self.deck, "CueSlip", 0));
                    messages.push(command(
                        self.deck,
                        "CueMomentary",
                        i32::from(deck.playing == Some(false)),
                    ));
                }
                self.releases.insert(number, hotcue(self.deck, cue, false));
                messages.push(hotcue(self.deck, cue, true));
                messages
            }
            _ => vec![],
        }
    }
    pub fn lights(&self, state: &State, ready: bool, flash: bool) -> Vec<[u8; 3]> {
        let mut notes = vec![];
        let deck = &state.decks[self.deck];
        let loaded = ready && deck.loaded == Some(true);
        for note in [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29,
            30, 41, 42, 43, 68, 69,
        ] {
            let on = match note {
                1 => loaded && deck.playing == Some(true),
                2 => self.held[2],
                10 => loaded && deck.loop_active == Some(true),
                20 => loaded && deck.synced == Some(true),
                16 => !self.tracks,
                17 | 18 => self.tracks,
                26 => self.held[26],
                27 => !self.selecting,
                42 => loaded && deck.tempo_slider.is_some_and(|v| v.abs() < 0.01),
                _ => false,
            };
            let enabled = match note {
                1 | 2 | 3 | 4 | 8 | 9 | 10 | 20 | 21 | 24 | 25 => loaded,
                16 | 17 | 18 | 26 | 27 => true,
                _ => false,
            };
            notes.push([
                0x90,
                note,
                if on {
                    127
                } else if enabled {
                    1
                } else {
                    0
                },
            ]);
        }
        let colors = [9, 4, 61, 17];
        notes.push([0x90, 40, colors[self.deck]]);
        for index in 0..8 {
            let color = if self.selecting {
                if index < 4 && (flash || index == self.deck) {
                    colors[index]
                } else {
                    0
                }
            } else if loaded && deck.cues.is_some_and(|c| c[index] > 0) {
                if deck.current_cue == Some(index as u8 + 1) && deck.playing == Some(true) && !flash
                {
                    0
                } else {
                    colors[self.deck]
                }
            } else {
                0
            };
            notes.push([0x90, 32 + index as u8, color]);
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state() -> State {
        let mut s = State::default();
        for d in &mut s.decks {
            d.loaded = Some(true);
            d.playing = Some(false);
            d.play_pending = Some(false);
            d.tempo_slider = Some(0.0);
            d.tempo_slider_enabled = Some(true);
        }
        s
    }
    fn press(c: &mut Control, n: u8, s: &State) -> Vec<OscMessage> {
        c.input([0x90, n, 127], s, true, Instant::now())
    }
    fn release(c: &mut Control, n: u8, s: &State) -> Vec<OscMessage> {
        c.input([0x80, n, 0], s, true, Instant::now())
    }
    fn select(c: &mut Control, d: u8, s: &State) {
        press(c, 26, s);
        press(c, 23, s);
        release(c, 23, s);
        release(c, 26, s);
        press(c, 32 + d, s);
        release(c, 32 + d, s);
    }
    #[test]
    fn any_deck_can_be_selected_independently_without_firing_cues() {
        let s = state();
        let mut a = Control::new(0);
        let mut b = Control::new(1);
        for deck in 0..4 {
            select(&mut a, deck, &s);
            assert_eq!(a.deck, deck as usize);
            assert_eq!(b.deck, 1);
            assert!(release(&mut a, 32 + deck, &s).is_empty());
        }
        select(&mut b, 0, &s);
        assert_eq!(b.deck, 0);
        assert_eq!(a.deck, 3);
        assert_eq!(press(&mut a, 1, &s), vec![command(3, "PlayPause", 1)]);
    }
    #[test]
    fn switch_releases_original_deck_and_late_releases_cannot_hit_new_deck() {
        let s = state();
        let mut c = Control::new(0);
        press(&mut c, 32, &s);
        press(&mut c, 24, &s);
        press(&mut c, 26, &s);
        let cleanup = press(&mut c, 23, &s);
        assert_eq!(cleanup.len(), 2);
        assert!(
            cleanup
                .iter()
                .all(|m| m.addr.starts_with("/AutoPilot/Deck/1/"))
        );
        assert!(press(&mut c, 35, &s).is_empty());
        assert_eq!(c.deck, 3);
        assert!(release(&mut c, 32, &s).is_empty());
        assert!(release(&mut c, 24, &s).is_empty());
    }
    #[test]
    fn pitch_requires_pair_pickup_and_rearms_after_switch_or_lock() {
        let s = state();
        let now = Instant::now();
        let mut c = Control::new(0);
        assert!(c.input([0xb0, 40, 0], &s, true, now).is_empty());
        assert!(c.input([0xb0, 8, 0], &s, true, now).is_empty());
        assert!(c.input([0xb0, 40, 0], &s, true, now).is_empty());
        c.input([0xb0, 8, 64], &s, true, now);
        c.input([0xb0, 40, 0], &s, true, now);
        c.input([0xb0, 8, 63], &s, true, now);
        let out = c.input([0xb0, 40, 0], &s, true, now);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].addr, "/AutoPilot/Deck/1/TempoSlider");
        select(&mut c, 2, &s);
        c.input([0xb0, 8, 0], &s, true, now);
        assert!(c.input([0xb0, 40, 0], &s, true, now).is_empty());
        let mut locked = s.clone();
        locked.decks[2].tempo_slider_enabled = Some(false);
        c.input([0xb0, 8, 64], &locked, true, now);
        assert!(c.input([0xb0, 40, 0], &locked, true, now).is_empty());
    }
    #[test]
    fn recovery_clears_holds_and_queue_but_preserves_assignment() {
        let s = state();
        let mut c = Control::new(2);
        press(&mut c, 2, &s);
        press(&mut c, 32, &s);
        assert_eq!(c.reset().len(), 2);
        assert_eq!(c.deck, 2);
        assert!(c.reset().is_empty());
        assert!(
            c.input([0x90, 1, 127], &s, false, Instant::now())
                .is_empty()
        );
        assert!(c.input([0xb0, 6, 1], &s, false, Instant::now()).is_empty());
    }
    #[test]
    fn track_replacement_discards_releases_and_pitch_timeout_discards_queue() {
        let mut s = state();
        let mut c = Control::new(0);
        press(&mut c, 32, &s);
        s.decks[0].title = "Replacement".into();
        assert!(release(&mut c, 32, &s).is_empty());
        let now = Instant::now();
        c.input([0xb0, 8, 64], &s, true, now);
        c.input([0xb0, 40, 0], &s, true, now);
        c.input([0xb0, 8, 63], &s, true, now);
        assert_eq!(c.input([0xb0, 40, 0], &s, true, now).len(), 1);
        c.input([0xb0, 8, 62], &s, true, now);
        assert!(c.input([0xb0, 40, 0], &s, true, now).is_empty());
        assert!(c.poll(&s, true, now + Duration::from_secs(1)).is_empty());
        assert!(c.poll(&s, true, now + Duration::from_secs(2)).is_empty());
        s.decks[0].tempo_slider = Some(-0.5);
        c.observe(&s);
        c.input([0xb0, 8, 61], &s, true, now);
        assert!(c.input([0xb0, 40, 0], &s, true, now).is_empty());
    }
    #[test]
    fn browser_load_guard_and_unassigned_controls() {
        let mut s = state();
        let mut c = Control::new(1);
        assert_eq!(press(&mut c, 16, &s), vec![browser("Left")]);
        assert_eq!(
            c.input([0xb0, 6, 127], &s, true, Instant::now()),
            vec![browser("Left"), browser("Up")]
        );
        assert_eq!(press(&mut c, 18, &s), vec![browser("L2")]);
        release(&mut c, 18, &s);
        s.decks[1].playing = Some(true);
        assert!(press(&mut c, 18, &s).is_empty());
        for note in [5, 6, 7, 19, 22, 23, 28, 29, 30, 40, 68, 69, 70] {
            assert!(press(&mut c, note, &s).is_empty());
        }
        for cc in [54, 55, 64] {
            assert!(c.input([0xb0, cc, 1], &s, true, Instant::now()).is_empty());
        }
    }
}
