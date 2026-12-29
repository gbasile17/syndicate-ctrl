use super::{
    Context, Driver, Registration, Reset, Service, ServiceFrame,
    action::Action,
    output::{Frame, Worker},
};
use crate::{
    config::Config, feedback::State, input_link::InputLink, recovery::Retry, status::Status,
};
use anyhow::Result;
use rosc::OscMessage;
use std::time::{Duration, Instant};

/// Testable device lifecycle without opening MIDI ports.
struct Mapping {
    driver: Box<dyn Driver>,
    was_ready: bool,
    epoch: u64,
    generation: u64,
}
impl Mapping {
    fn reset(&mut self, reason: Reset) -> Vec<Action> {
        self.driver
            .reset(reason)
            .into_iter()
            .filter(|a| {
                if a.release() {
                    true
                } else {
                    eprintln!("Discarded non-release action from controller reset hook");
                    false
                }
            })
            .collect()
    }
    fn process(
        &mut self,
        events: Vec<[u8; 3]>,
        ctx: &Context<'_>,
        epoch: u64,
        generation: u64,
        connected: bool,
    ) -> Vec<Action> {
        let input_changed = generation != self.generation;
        let changed = input_changed || epoch != self.epoch || (self.was_ready && !ctx.ready);
        let mut actions = if changed {
            self.reset(if input_changed {
                Reset::InputChanged
            } else {
                Reset::ApplicationChanged
            })
        } else {
            vec![]
        };
        let allow = ctx.ready && self.was_ready && !changed && connected;
        self.epoch = epoch;
        self.generation = generation;
        self.was_ready = ctx.ready;
        let local = Context {
            state: ctx.state,
            ready: allow,
            now: ctx.now,
            flash: ctx.flash,
        };
        self.driver.observe(&local);
        for bytes in events {
            let next = self.driver.input(bytes, &local);
            if allow {
                actions.extend(next);
            }
        }
        if connected {
            let next = self.driver.poll(&local);
            if allow {
                actions.extend(next);
            }
        }
        actions
    }
}
struct Slot {
    input: InputLink,
    mapping: Mapping,
    registration: RegistrationMetadata,
    lights: Option<Worker>,
    last_status: Instant,
    light_retry: Retry,
    service: Option<Box<dyn Service>>,
}
struct RegistrationMetadata {
    key: String,
    output: Option<super::profile::PortMatch>,
    output_id: Option<String>,
}
pub struct Manager {
    slots: Vec<Slot>,
    status: Status,
    start: Instant,
    live: bool,
    resync_requested: bool,
}
impl Manager {
    pub fn for_bridge(
        config: &Config,
        input_port: &str,
        presentation_port: Option<&str>,
        status: Status,
        live: bool,
    ) -> Result<Self> {
        let mut registrations = super::registry::build(config)?;
        registrations.insert(
            0,
            super::registry::primary(config, input_port, presentation_port),
        );
        Ok(Self::new(registrations, status, live))
    }
    #[cfg(test)]
    pub fn from_config(config: &Config, status: Status, live: bool) -> Result<Self> {
        Ok(Self::new(super::registry::build(config)?, status, live))
    }
    pub fn new(registrations: Vec<Registration>, status: Status, live: bool) -> Self {
        let now = Instant::now();
        let slots = registrations
            .into_iter()
            .map(|r| {
                status.register(&r.key, &r.label);
                if r.service.is_none() || r.output.is_some() {
                    status.register(&format!("{}_leds", r.key), &format!("{} LEDs", r.label));
                }
                Slot {
                    input: InputLink::with_profile(r.input, r.input_id, now),
                    mapping: Mapping {
                        driver: r.driver,
                        was_ready: false,
                        epoch: 0,
                        generation: 0,
                    },
                    registration: RegistrationMetadata {
                        key: r.key,
                        output: r.output,
                        output_id: r.output_id,
                    },
                    lights: None,
                    last_status: now - Duration::from_secs(1),
                    light_retry: Retry::new(now),
                    service: r.service,
                }
            })
            .collect();
        Self {
            slots,
            status,
            start: now,
            live,
            resync_requested: false,
        }
    }
    pub fn generation(&self) -> u64 {
        self.slots
            .iter()
            .map(|s| s.input.generation)
            .max()
            .unwrap_or(0)
    }
    pub fn take_resync_request(&mut self) -> bool {
        std::mem::take(&mut self.resync_requested)
    }
    pub fn invalidate(&mut self, epoch: u64) -> Vec<OscMessage> {
        self.slots
            .iter_mut()
            .flat_map(|s| {
                let releases = s.mapping.reset(Reset::ApplicationChanged);
                s.mapping.epoch = epoch;
                s.mapping.was_ready = false;
                releases
            })
            .filter_map(Action::message)
            .collect()
    }
    pub fn connected(&self) -> bool {
        self.slots.iter().any(|s| s.input.is_connected())
    }
    pub fn reset(&mut self) -> Vec<OscMessage> {
        self.slots
            .iter_mut()
            .flat_map(|s| s.mapping.reset(Reset::Shutdown))
            .filter_map(Action::message)
            .collect()
    }
    pub fn poll(
        &mut self,
        state: &State,
        ready: bool,
        epoch: u64,
        now: Instant,
        reserved_inputs: &[String],
    ) -> Vec<OscMessage> {
        let mut commands = vec![];
        let ctx = Context {
            state,
            ready,
            now,
            flash: self.start.elapsed().as_millis() % 500 < 250,
        };
        for index in 0..self.slots.len() {
            let excluded = self
                .slots
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .filter_map(|(_, s)| s.input.selected_id().map(str::to_owned))
                .chain(reserved_inputs.iter().cloned())
                .collect();
            let slot = &mut self.slots[index];
            slot.input.exclude(excluded);
            let previous_generation = slot.input.generation;
            let events = slot.input.poll(now);
            if slot.input.generation != previous_generation {
                self.resync_requested = true;
            }
            let actions = slot.mapping.process(
                events,
                &ctx,
                epoch,
                slot.input.generation,
                slot.input.is_connected(),
            );
            let mut local_requests = vec![];
            for action in actions {
                match action {
                    Action::Local(request) => local_requests.push(request),
                    other => commands.extend(other.message()),
                }
            }
            if slot.last_status.elapsed() >= Duration::from_millis(250) {
                let detail = if slot.input.is_connected() {
                    format!(
                        "{} · input ID {}",
                        slot.mapping.driver.detail(),
                        slot.input.selected_id().unwrap_or("name-matched")
                    )
                } else {
                    slot.input
                        .last_error
                        .clone()
                        .unwrap_or("Waiting for MIDI input".into())
                };
                self.status.component(
                    &slot.registration.key,
                    if slot.input.is_connected() {
                        "online"
                    } else {
                        "waiting"
                    },
                    &detail,
                );
                slot.last_status = now;
            }
            if let Some(service) = &mut slot.service {
                service.update(
                    ServiceFrame {
                        state: slot.mapping.driver.snapshot(&ctx),
                        generation: slot.input.generation,
                        connected: slot.input.is_connected(),
                    },
                    &local_requests,
                    self.live,
                    &self.status,
                    now,
                );
                if slot.registration.output.is_none() {
                    continue;
                }
            }
            let key = format!("{}_leds", slot.registration.key);
            if !self.live || slot.registration.output.is_none() {
                self.status.component(
                    &key,
                    "disabled",
                    if self.live {
                        "No feedback output defined by module"
                    } else {
                        "Dry run; no MIDI output"
                    },
                );
                continue;
            }
            if slot.lights.as_ref().is_some_and(Worker::finished) {
                slot.lights = None;
                slot.light_retry.failed(now);
            }
            if slot.lights.is_none() && slot.light_retry.due(now) {
                match Worker::new(
                    key,
                    slot.registration.output.clone().unwrap(),
                    slot.registration.output_id.clone(),
                    self.status.clone(),
                ) {
                    Ok(worker) => {
                        slot.lights = Some(worker);
                        slot.light_retry.reset(now);
                    }
                    Err(e) => {
                        eprintln!("Controller output worker unavailable: {e}");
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
                    notes: slot.mapping.driver.feedback(&ctx),
                });
            }
        }
        commands
    }
}
#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
