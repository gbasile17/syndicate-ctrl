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
    fn beat_numbers_and_bar_positions() {
        assert_eq!((at(0.0).beat_number(), at(0.0).beat_in_bar()), (1, 1));
        assert_eq!((at(2.5).beat_number(), at(2.5).beat_in_bar()), (3, 3));
        assert_eq!((at(4.0).beat_number(), at(4.0).beat_in_bar()), (5, 1));
        assert_eq!(at(-0.5).beat_in_bar(), 4);
        assert_eq!(at(-3.0).beat_number(), 1);
    }
}
