//! Shared short-MIDI feedback worker. Hardware protocols only produce frames.
use super::profile::PortMatch;
use crate::{recovery::Output, status::Status};
use anyhow::{Result, anyhow, bail};
use midir::{MidiOutput, MidiOutputConnection};
use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
#[cfg(target_os = "macos")]
fn entity(id: &str) -> Option<(u32, u32)> {
    let id = id.parse::<u32>().ok()? as i32;
    let (mut object, mut kind, mut entity, mut device) = (0, 0, 0, 0);
    unsafe {
        if coremidi_sys::MIDIObjectFindByUniqueID(id, &mut object, &mut kind) != 0 || object == 0 {
            return None;
        }
        if coremidi_sys::MIDIEndpointGetEntity(object, &mut entity) != 0 || entity == 0 {
            return None;
        }
        if coremidi_sys::MIDIEntityGetDevice(entity, &mut device) != 0 {
            return None;
        }
    }
    Some((entity, device))
}
#[cfg(not(target_os = "macos"))]
fn entity(_: &str) -> Option<(u32, u32)> {
    None
}
fn delta(previous: &[[u8; 3]], next: &[[u8; 3]]) -> Result<Vec<[u8; 3]>> {
    anyhow::ensure!(next.len() <= 512, "LED frame exceeds 512 controls");
    let mut keys = std::collections::HashSet::new();
    for message in next {
        anyhow::ensure!(
            matches!(message[0] & 0xf0, 0x90 | 0xb0) && message[1] < 128 && message[2] < 128,
            "Invalid LED frame"
        );
        anyhow::ensure!(
            keys.insert((message[0], message[1])),
            "Duplicate LED address in frame"
        );
    }
    let mut result: Vec<_> = previous
        .iter()
        .filter(|old| !keys.contains(&(old[0], old[1])))
        .map(|old| [old[0], old[1], 0])
        .collect();
    result.extend(
        next.iter()
            .filter(|message| !previous.contains(message))
            .copied(),
    );
    Ok(result)
}

struct Lights {
    connection: MidiOutputConnection,
    previous: Vec<[u8; 3]>,
}
impl Lights {
    fn open(input_id: &str, configured: Option<&str>, ports: &PortMatch) -> Result<Self> {
        let output = MidiOutput::new("synctl controller feedback")?;
        let mut candidates: Vec<_> = output
            .ports()
            .into_iter()
            .filter(|p| output.port_name(p).is_ok_and(|n| ports.matches(&n)))
            .collect();
        if let Some(id) = configured {
            candidates.retain(|p| p.id() == id);
        } else if let Some((source_entity, source_device)) = entity(input_id) {
            let same: Vec<_> = candidates
                .iter()
                .filter(|p| entity(&p.id()).is_some_and(|(e, _)| e == source_entity))
                .cloned()
                .collect();
            if same.len() == 1 {
                candidates = same;
            } else {
                candidates
                    .retain(|p| entity(&p.id()).is_some_and(|(_, d)| d != 0 && d == source_device));
            }
        } else {
            bail!(
                "Cannot safely pair feedback output with input ID {input_id}; configure output_id"
            );
        }
        if candidates.len() != 1 {
            bail!("Ambiguous/missing output for input ID {input_id}; configure output_id");
        }
        let connection = output
            .connect(&candidates[0], "synctl controller feedback")
            .map_err(|e| anyhow!(e.to_string()))?;
        Ok(Self {
            connection,
            previous: vec![],
        })
    }
    fn update(&mut self, notes: &[[u8; 3]]) -> Result<()> {
        for message in delta(&self.previous, notes)? {
            self.connection.send(&message)?;
        }
        self.previous = notes.to_vec();
        Ok(())
    }
}
impl Drop for Lights {
    fn drop(&mut self) {
        for note in &self.previous {
            let _ = self.connection.send(&[note[0], note[1], 0]);
        }
    }
}
pub struct Frame {
    pub input_id: Option<String>,
    pub generation: u64,
    pub notes: Vec<[u8; 3]>,
}
pub struct Worker {
    tx: Option<mpsc::SyncSender<Frame>>,
    worker: Option<JoinHandle<()>>,
}
impl Worker {
    pub fn new(
        key: String,
        ports: PortMatch,
        output_id: Option<String>,
        status: Status,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Frame>(1);
        let worker = thread::Builder::new()
            .name(format!("{key}-feedback"))
            .spawn(move || {
                let mut output = Output::new("Controller feedback", Instant::now());
                let mut current = Frame {
                    input_id: None,
                    generation: 0,
                    notes: vec![],
                };
                loop {
                    crate::midi::poll_platform_events();
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(frame) => {
                            if frame.input_id != current.input_id
                                || frame.generation != current.generation
                            {
                                output.reset(Instant::now());
                            }
                            current = frame;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                    }
                    if let Some(id) = &current.input_id {
                        output.tick(
                            Instant::now(),
                            || Lights::open(id, output_id.as_deref(), &ports),
                            |lights, _| lights.update(&current.notes),
                        );
                        status.component(
                            &key,
                            if output.get().is_some() {
                                "online"
                            } else {
                                "waiting"
                            },
                            output.problem().unwrap_or("MIDI feedback active"),
                        );
                    } else {
                        status.component(&key, "waiting", "Waiting for paired input");
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            worker: Some(worker),
        })
    }
    pub fn publish(&self, frame: Frame) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(frame);
        }
    }
    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod frame_tests {
    use super::delta;
    #[test]
    fn removed_or_reordered_controls_do_not_leave_stale_leds() {
        let old = [[0x90, 1, 127], [0x90, 2, 127]];
        assert_eq!(delta(&old, &[[0x90, 2, 127]]).unwrap(), vec![[0x90, 1, 0]]);
        assert!(
            delta(&old, &[[0x90, 2, 127], [0x90, 1, 127]])
                .unwrap()
                .is_empty()
        );
        assert!(delta(&[], &[[0x90, 1, 127], [0x90, 1, 0]]).is_err());
        assert!(delta(&[], &[[0xb0, 1, 255]]).is_err());
    }
}
