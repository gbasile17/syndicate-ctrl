use crate::{
    config::Lc6000Config, feedback::State, input_link::InputLink, lc6000::Control,
    recovery::Output, status::Status,
};
use anyhow::{Result, anyhow, bail};
use midir::{MidiOutput, MidiOutputConnection};
use rosc::OscMessage;
use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// The same CoreMIDI entity is stronger evidence than a shared display name.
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

struct Lights {
    connection: MidiOutputConnection,
    previous: Vec<[u8; 3]>,
}
impl Lights {
    fn open(input_id: &str, configured: Option<&str>) -> Result<Self> {
        let output = MidiOutput::new("synctl LC6000 LEDs")?;
        let source = entity(input_id);
        let mut ports: Vec<_> = output
            .ports()
            .into_iter()
            .filter(|p| {
                output
                    .port_name(p)
                    .is_ok_and(|n| n.to_uppercase().contains("LC6000"))
            })
            .collect();
        if let Some(id) = configured {
            ports.retain(|p| p.id() == id);
        } else if let Some((source_entity, source_device)) = source {
            let same_entity: Vec<_> = ports
                .iter()
                .filter(|p| entity(&p.id()).is_some_and(|(e, _)| e == source_entity))
                .cloned()
                .collect();
            if same_entity.len() == 1 {
                ports = same_entity;
            } else {
                ports
                    .retain(|p| entity(&p.id()).is_some_and(|(_, d)| d != 0 && d == source_device));
            }
        } else {
            bail!("Cannot safely pair LED output with input ID {input_id}; configure output_id");
        }
        if ports.len() != 1 {
            bail!("Ambiguous/missing LC6000 output for input ID {input_id}; configure output_id");
        }
        let connection = output
            .connect(&ports[0], "synctl LC6000 LEDs")
            .map_err(|e| anyhow!(e.to_string()))?;
        Ok(Self {
            connection,
            previous: vec![],
        })
    }
    fn update(&mut self, notes: &[[u8; 3]]) -> Result<()> {
        for (i, note) in notes.iter().enumerate() {
            if self.previous.get(i) != Some(note) {
                self.connection.send(note)?;
            }
        }
        self.previous = notes.to_vec();
        Ok(())
    }
}
impl Drop for Lights {
    fn drop(&mut self) {
        for note in &self.previous {
            let _ = self.connection.send(&[0x90, note[1], 0]);
        }
    }
}
struct Frame {
    input_id: Option<String>,
    generation: u64,
    notes: Vec<[u8; 3]>,
}
struct LightWorker {
    tx: Option<mpsc::SyncSender<Frame>>,
    worker: Option<JoinHandle<()>>,
}
impl LightWorker {
    fn new(index: usize, output_id: Option<String>, status: Status) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Frame>(1);
        let worker = thread::Builder::new()
            .name(format!("lc6000-{}-leds", index + 1))
            .spawn(move || {
                let mut output = Output::new("LC6000 LEDs", Instant::now());
                let mut current = Frame {
                    input_id: None,
                    generation: 0,
                    notes: vec![],
                };
                let key = format!("lc{}_leds", index + 1);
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
                            || Lights::open(id, output_id.as_deref()),
                            |lights, _| lights.update(&current.notes),
                        );
                        status.component(
                            &key,
                            if output.get().is_some() {
                                "online"
                            } else {
                                "waiting"
                            },
                            output
                                .problem()
                                .unwrap_or("Deck ring and button LEDs active"),
                        );
                    } else {
                        status.component(&key, "waiting", "Waiting for paired LC6000 input");
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            worker: Some(worker),
        })
    }
    fn publish(&self, frame: Frame) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(frame);
        }
    }
    fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }
}
impl Drop for LightWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
struct Slot {
    input: InputLink,
    control: Control,
    lights: Option<LightWorker>,
    config: Lc6000Config,
    last_status: Instant,
    light_retry: crate::recovery::Retry,
}
pub struct Hub {
    slots: Vec<Slot>,
    status: Status,
    was_ready: bool,
    epoch: u64,
    start: Instant,
    live: bool,
}
impl Hub {
    pub fn new(configs: &[Lc6000Config], status: Status, live: bool) -> Self {
        let now = Instant::now();
        let slots = configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                status.register(&format!("lc{}", i + 1), &format!("LC6000 {}", i + 1));
                status.register(
                    &format!("lc{}_leds", i + 1),
                    &format!("LC6000 {} LEDs", i + 1),
                );
                Slot {
                    input: InputLink::lc6000(c.input_id.clone(), now),
                    control: Control::new(c.initial_deck.saturating_sub(1).min(3)),
                    lights: None,
                    config: c.clone(),
                    last_status: now - Duration::from_secs(1),
                    light_retry: crate::recovery::Retry::new(now),
                }
            })
            .collect();
        Self {
            slots,
            status,
            was_ready: false,
            epoch: 0,
            start: now,
            live,
        }
    }
    pub fn connected(&self) -> bool {
        self.slots.iter().any(|s| s.input.is_connected())
    }
    pub fn reset(&mut self) -> Vec<OscMessage> {
        self.slots
            .iter_mut()
            .flat_map(|s| s.control.reset())
            .collect()
    }
    pub fn poll(
        &mut self,
        state: &State,
        ready: bool,
        epoch: u64,
        now: Instant,
    ) -> Vec<OscMessage> {
        let changed = epoch != self.epoch || (self.was_ready && !ready);
        let mut commands = if changed { self.reset() } else { vec![] };
        self.epoch = epoch;
        let allow = ready && self.was_ready && !changed;
        self.was_ready = ready;
        for index in 0..self.slots.len() {
            let excluded = self
                .slots
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .filter_map(|(_, s)| s.input.selected_id().map(str::to_owned))
                .collect();
            let slot = &mut self.slots[index];
            slot.input.exclude(excluded);
            let generation = slot.input.generation;
            let events = slot.input.poll(now);
            if generation != slot.input.generation {
                commands.extend(slot.control.reset());
            }
            for bytes in events {
                commands.extend(slot.control.input(
                    bytes,
                    state,
                    allow && generation == slot.input.generation,
                    now,
                ));
            }
            if slot.input.is_connected() {
                commands.extend(slot.control.poll(state, ready, now));
            }
            if slot.last_status.elapsed() >= Duration::from_millis(250) {
                let key = format!("lc{}", index + 1);
                let detail = if slot.input.is_connected() {
                    format!(
                        "Deck {}{} · input ID {}",
                        slot.control.deck + 1,
                        if slot.control.selecting {
                            " · select with pads 1–4"
                        } else {
                            ""
                        },
                        slot.input.selected_id().unwrap_or("unknown")
                    )
                } else {
                    slot.input
                        .last_error
                        .clone()
                        .unwrap_or("Waiting for LC6000".into())
                };
                self.status.component(
                    &key,
                    if slot.input.is_connected() {
                        "online"
                    } else {
                        "waiting"
                    },
                    &detail,
                );
                slot.last_status = now;
            }
            if !self.live {
                self.status.component(
                    &format!("lc{}_leds", index + 1),
                    "disabled",
                    "Dry run; no MIDI output",
                );
                continue;
            }
            if slot.lights.as_ref().is_some_and(|w| w.finished()) {
                slot.lights = None;
                slot.light_retry.failed(now);
            }
            if slot.lights.is_none() && slot.light_retry.due(now) {
                match LightWorker::new(index, slot.config.output_id.clone(), self.status.clone()) {
                    Ok(worker) => {
                        slot.lights = Some(worker);
                        slot.light_retry.reset(now);
                    }
                    Err(error) => {
                        eprintln!("LC6000 LED worker unavailable: {error}");
                        slot.light_retry.failed(now);
                    }
                }
            }
            if let Some(worker) = &slot.lights {
                worker.publish(Frame {
                    input_id: if slot.input.is_connected() {
                        slot.input.selected_id().map(str::to_owned)
                    } else {
                        None
                    },
                    generation: slot.input.generation,
                    notes: slot.control.lights(
                        state,
                        ready,
                        self.start.elapsed().as_millis() % 500 < 250,
                    ),
                });
            }
        }
        commands
    }
}

#[cfg(test)]
#[path = "lc6000_link_tests.rs"]
mod tests;
