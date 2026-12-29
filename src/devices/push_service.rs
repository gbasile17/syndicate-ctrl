//! Device-owned outputs: no Push-specific output orchestration remains in bridge.rs.
use super::{Service, ServiceFrame, action::LocalAction};
use crate::{display, eject_midi::EjectMidi, recovery::Retry, status::Status};
use anyhow::Result;
use std::{sync::mpsc, thread::JoinHandle, time::Instant};
type Worker = (mpsc::SyncSender<display::Snapshot>, JoinHandle<Result<()>>);
pub struct PushService {
    port: Option<String>,
    eject_enabled: bool,
    presentation: Option<Worker>,
    presentation_retry: Retry,
    eject: Option<EjectMidi>,
    eject_retry: Retry,
}
impl PushService {
    pub fn new(port: Option<String>, eject_enabled: bool) -> Self {
        let now = Instant::now();
        Self {
            port,
            eject_enabled,
            presentation: None,
            presentation_retry: Retry::new(now),
            eject: None,
            eject_retry: Retry::new(now),
        }
    }
}
impl Service for PushService {
    fn update(
        &mut self,
        frame: ServiceFrame,
        requests: &[LocalAction],
        live: bool,
        status: &Status,
        now: Instant,
    ) {
        if !live || !self.eject_enabled {
            status.component("eject", "disabled", "Virtual MIDI eject is not in use");
        } else if self.eject.is_none() && self.eject_retry.due(now) {
            match EjectMidi::open() {
                Ok(output) => {
                    self.eject = Some(output);
                    self.eject_retry.reset(now);
                    status.component(
                        "eject",
                        "online",
                        "Port available; app mapping not verified",
                    );
                }
                Err(error) => {
                    status.component("eject", "waiting", &format!("{error:#}"));
                    self.eject_retry.failed(now);
                }
            }
        }
        for request in requests {
            let LocalAction::MidiEject { deck } = request;
            if !live {
                println!("WOULD SEND MIDI eject deck {}", deck.number());
                continue;
            }
            if !frame.connected || !self.eject_enabled {
                continue;
            }
            if let Some(output) = &mut self.eject {
                if let Err(error) = output.fire(deck.index(), now) {
                    status.component("eject", "waiting", &format!("Send failed: {error:#}"));
                    self.eject = None;
                    self.eject_retry.failed(now);
                }
            } else {
                eprintln!("Eject request discarded: MIDI output unavailable.");
            }
        }
        if let Some(output) = &mut self.eject
            && let Err(error) = output.poll(now)
        {
            status.component("eject", "waiting", &format!("Release failed: {error:#}"));
            self.eject = None;
            self.eject_retry.failed(now);
        }
        if !live || self.port.is_none() {
            status.component("display", "disabled", "Controls-only mode");
            status.component("leds", "disabled", "Controls-only mode");
            return;
        }
        if self
            .presentation
            .as_ref()
            .is_some_and(|(_, worker)| worker.is_finished())
        {
            status.component(
                "display",
                "waiting",
                "Presentation worker stopped; restarting",
            );
            status.component("leds", "waiting", "Presentation worker stopped; restarting");
            let (sender, worker) = self.presentation.take().unwrap();
            drop(sender);
            match worker.join() {
                Ok(Err(e)) => eprintln!("Push presentation failed: {e:#}"),
                Err(_) => eprintln!("Push presentation worker panicked"),
                _ => (),
            }
            self.presentation_retry.failed(now);
        }
        if self.presentation.is_none() && self.presentation_retry.due(now) {
            match display::spawn_worker(self.port.as_ref().unwrap().clone(), status.clone()) {
                Ok(worker) => {
                    self.presentation = Some(worker);
                    self.presentation_retry.reset(now);
                }
                Err(error) => {
                    status.component("display", "waiting", &format!("{error:#}"));
                    status.component("leds", "waiting", "Waiting for presentation worker");
                    self.presentation_retry.failed(now);
                }
            }
        }
        if let Some((sender, _)) = &self.presentation {
            let state = if frame.connected {
                frame.state
            } else {
                Default::default()
            };
            let _ = sender.try_send(display::Snapshot {
                state,
                input_generation: frame.generation,
            });
        }
    }
}
impl Drop for PushService {
    fn drop(&mut self) {
        self.eject.take();
        if let Some((sender, worker)) = self.presentation.take() {
            drop(sender);
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dry_run_never_opens_usb_or_virtual_midi() {
        let config = toml::from_str(include_str!("../../config/default.toml")).unwrap();
        let status = Status::new(&config, false);
        let mut service = PushService::new(Some("Must not be opened".into()), true);
        service.update(
            ServiceFrame {
                state: Default::default(),
                generation: 1,
                connected: true,
            },
            &[LocalAction::MidiEject {
                deck: super::super::action::DeckId::new(1).unwrap(),
            }],
            false,
            &status,
            Instant::now(),
        );
        assert!(service.presentation.is_none());
        assert!(service.eject.is_none());
    }
}
