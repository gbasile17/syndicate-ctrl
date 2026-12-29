//! Musical clock source for the virtual player: Ableton Link (Syndicate always joins Link).
use rusty_link::{AblLink, SessionState};

/// One reading of the shared musical timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// Clock time of this reading, in microseconds (clock-specific epoch).
    pub micros: i64,
    pub tempo: f64,
    /// Beat position on the timeline (0.0 = first downbeat of the bar grid).
    pub beat: f64,
    /// Number of other peers in the session (Syndicate, Ableton Live, ...).
    pub peers: u64,
}

impl Sample {
    /// Beat counter for DJ Link status packets (1-based).
    pub fn beat_number(&self) -> u32 {
        (self.beat.floor() as i64 + 1).clamp(1, u32::MAX as i64) as u32
    }
    /// Position within a 4-beat bar, 1..=4.
    pub fn beat_in_bar(&self) -> u8 {
        (self.beat.floor().rem_euclid(4.0) as u8) + 1
    }
}

pub trait Clock: Send + Sync {
    fn sample(&self) -> Sample;
    /// Current clock time in microseconds (same epoch as `Sample::micros`).
    fn now_micros(&self) -> i64;
    /// Clock time of a beat position on the current timeline.
    fn time_at_beat(&self, beat: f64) -> i64;
    /// Change the shared tempo (all Link peers follow).
    fn set_tempo(&self, bpm: f64);
    /// Put `beat` at clock time `micros` for the whole session (phase alignment to an outside clock).
    fn force_beat_at(&self, beat: f64, micros: i64);
}

/// Ableton Link peer. Quantum 4 = one bar, so beat 0 of the bar matches Link's bar phase.
pub struct LinkClock {
    link: AblLink,
    state: std::sync::Mutex<SessionState>,
}

pub const QUANTUM: f64 = 4.0;

impl LinkClock {
    pub fn new(initial_bpm: f64) -> Self {
        let link = AblLink::new(initial_bpm);
        link.enable(true);
        Self {
            link,
            state: std::sync::Mutex::new(SessionState::new()),
        }
    }
}

impl Clock for LinkClock {
    fn sample(&self) -> Sample {
        let mut state = self.state.lock().unwrap();
        self.link.capture_app_session_state(&mut state);
        let micros = self.link.clock_micros();
        Sample {
            micros,
            tempo: state.tempo(),
            beat: state.beat_at_time(micros, QUANTUM),
            peers: self.link.num_peers(),
        }
    }
    fn now_micros(&self) -> i64 {
        self.link.clock_micros()
    }
    fn time_at_beat(&self, beat: f64) -> i64 {
        let mut state = self.state.lock().unwrap();
        self.link.capture_app_session_state(&mut state);
        state.time_at_beat(beat, QUANTUM)
    }
    fn set_tempo(&self, bpm: f64) {
        let mut state = self.state.lock().unwrap();
        self.link.capture_app_session_state(&mut state);
        state.set_tempo(bpm.clamp(20.0, 999.0), self.link.clock_micros());
        self.link.commit_app_session_state(&state);
    }
    fn force_beat_at(&self, beat: f64, micros: i64) {
        let mut state = self.state.lock().unwrap();
        self.link.capture_app_session_state(&mut state);
        state.force_beat_at_time(beat, micros, QUANTUM);
        self.link.commit_app_session_state(&state);
    }
}

/// Phase correction toward an outside beat: given our beat position `beat_now` at the moment the
/// outside beat `beat_in_bar` (1..=4) happened, return the integer beat it should be, or None if we
/// are already within `tolerance_beats`.
pub fn phase_target(beat_now: f64, beat_in_bar: u8, tolerance_beats: f64) -> Option<f64> {
    let want = f64::from(beat_in_bar.clamp(1, 4) - 1);
    // Nearest integer k with k mod 4 == want.
    let base = (beat_now - want) / 4.0;
    let k = base.round() * 4.0 + want;
    ((beat_now - k).abs() > tolerance_beats).then_some(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(beat: f64) -> Sample {
        Sample {
            micros: 0,
            tempo: 120.0,
            beat,
            peers: 1,
        }
    }

    #[test]
    fn phase_targets_pick_the_nearest_matching_bar_position() {
        assert_eq!(phase_target(8.02, 1, 0.01), Some(8.0));
        assert_eq!(phase_target(8.005, 1, 0.01), None);
        assert_eq!(phase_target(9.9, 3, 0.01), Some(10.0));
        assert_eq!(phase_target(7.6, 1, 0.01), Some(8.0));
        assert_eq!(phase_target(5.4, 2, 0.01), Some(5.0));
        assert_eq!(phase_target(0.1, 4, 0.01), Some(-1.0));
    }

    #[test]
    fn beat_numbers_and_bar_positions() {
        assert_eq!((at(0.0).beat_number(), at(0.0).beat_in_bar()), (1, 1));
        assert_eq!((at(2.5).beat_number(), at(2.5).beat_in_bar()), (3, 3));
        assert_eq!((at(4.0).beat_number(), at(4.0).beat_in_bar()), (5, 1));
        assert_eq!(at(-0.5).beat_in_bar(), 4);
        assert_eq!(at(-3.0).beat_number(), 1);
    }
}
