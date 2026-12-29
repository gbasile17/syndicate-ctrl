//! Compiled controller modules. See docs/adding-a-controller.md.
pub mod action;
pub mod controls;
mod output;
pub mod profile;
pub mod push;
mod push_service;
mod registry;
mod runtime;
mod simple_midi;
use crate::feedback::State;
use action::Action;
pub use runtime::Manager;
use std::time::Instant;

pub struct Context<'a> {
    pub state: &'a State,
    pub ready: bool,
    pub now: Instant,
    pub flash: bool,
}
#[derive(Clone, Copy, Debug)]
pub enum Reset {
    InputChanged,
    ApplicationChanged,
    Shutdown,
}
/// Pure mapping logic. No sockets, MIDI connections, threads, or sleeps in a driver.
/// The runtime owns retries, generations, output workers, status and readiness gates.
pub trait Driver: Send {
    fn observe(&mut self, _ctx: &Context<'_>) {}
    /// Device-local UI overlay, separate from the authoritative state.
    fn snapshot(&self, ctx: &Context<'_>) -> State {
        ctx.state.clone()
    }
    fn input(&mut self, bytes: [u8; 3], ctx: &Context<'_>) -> Vec<Action>;
    fn poll(&mut self, _ctx: &Context<'_>) -> Vec<Action> {
        vec![]
    }
    /// Clear pending gestures. Only release actions from this hook are forwarded.
    fn reset(&mut self, reason: Reset) -> Vec<Action>;
    fn feedback(&self, _ctx: &Context<'_>) -> Vec<[u8; 3]> {
        vec![]
    }
    fn detail(&self) -> String;
}
/// Optional device-owned hardware service (USB display, virtual MIDI, etc.).
/// Implementations must offload blocking presentation I/O and bound local output work.
pub struct ServiceFrame {
    pub state: State,
    pub generation: u64,
    pub connected: bool,
}
pub trait Service {
    fn update(
        &mut self,
        frame: ServiceFrame,
        requests: &[action::LocalAction],
        live: bool,
        status: &crate::status::Status,
        now: Instant,
    );
}
pub struct Registration {
    pub key: String,
    pub label: String,
    pub input: profile::InputProfile,
    pub input_id: Option<String>,
    pub output: Option<profile::PortMatch>,
    pub output_id: Option<String>,
    pub driver: Box<dyn Driver>,
    pub service: Option<Box<dyn Service>>,
}
