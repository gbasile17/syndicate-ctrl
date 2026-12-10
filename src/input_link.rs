use crate::recovery::Retry;
use anyhow::{Result, anyhow, bail};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiInputPort};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

fn accepted(bytes: &[u8]) -> Option<[u8; 3]> {
    if bytes == [0xfe] {
        return Some([0xfe, 0, 0]);
    }
    if bytes.len() == 3
        && ((matches!(bytes[0], 0x80 | 0x90) && (36..=99).contains(&bytes[1]) && bytes[2] <= 127)
            || matches!(bytes, [0xb0, 3 | 9 | 14 | 20..=27 | 71..=79, 0..=127]))
    {
        Some([bytes[0], bytes[1], bytes[2]])
    } else {
        None
    }
}
struct Connected {
    // Dropped before the receiver, so callbacks cannot outlive this generation.
    _connection: MidiInputConnection<()>,
    port: MidiInputPort,
    rx: mpsc::Receiver<[u8; 3]>,
    overflow: Arc<AtomicBool>,
    heartbeat: Option<Instant>,
}
#[derive(Clone, Copy)]
enum DeviceKind {
    Push,
    Lc6000,
}
pub struct InputLink {
    name: String,
    kind: DeviceKind,
    selected_id: Option<String>,
    excluded_ids: Vec<String>,
    connected: Option<Connected>,
    retry: Retry,
    next_probe: Instant,
    pub generation: u64,
    pub last_error: Option<String>,
}
impl InputLink {
    pub fn new(name: &str, now: Instant) -> Self {
        Self {
            name: name.into(),
            kind: DeviceKind::Push,
            selected_id: None,
            excluded_ids: vec![],
            connected: None,
            retry: Retry::new(now),
            next_probe: now,
            generation: 0,
            last_error: None,
        }
    }
    pub fn lc6000(id: Option<String>, now: Instant) -> Self {
        let mut link = Self::new("LC6000", now);
        link.kind = DeviceKind::Lc6000;
        link.selected_id = id;
        link
    }
    pub fn selected_id(&self) -> Option<&str> {
        self.selected_id.as_deref()
    }
    pub fn exclude(&mut self, ids: Vec<String>) {
        self.excluded_ids = ids;
    }
    pub fn is_connected(&self) -> bool {
        self.connected.is_some()
    }
    fn find(&self) -> Result<(MidiInput, MidiInputPort)> {
        let mut input = MidiInput::new("synctl bridge")?;
        input.ignore(Ignore::None);
        let mut ports: Vec<_> = input
            .ports()
            .into_iter()
            .filter(|p| {
                let name_matches = input.port_name(p).is_ok_and(|n| match self.kind {
                    DeviceKind::Push => n == self.name,
                    DeviceKind::Lc6000 => n.to_uppercase().contains("LC6000"),
                });
                name_matches
                    && self.selected_id.as_ref().is_none_or(|id| *id == p.id())
                    && !self.excluded_ids.contains(&p.id())
            })
            .collect();
        if matches!(self.kind, DeviceKind::Lc6000) && self.selected_id.is_none() {
            ports.sort_by_key(|p| p.id());
            ports.truncate(1);
        }
        if ports.len() != 1 {
            bail!(
                "Expected one MIDI input {:?}; found {}",
                self.name,
                ports.len()
            );
        }
        Ok((input, ports[0].clone()))
    }
    fn connect(&mut self, now: Instant) -> Result<()> {
        let (input, port) = self.find()?;
        let (tx, rx) = mpsc::sync_channel(1024);
        let overflow = Arc::new(AtomicBool::new(false));
        let callback_overflow = overflow.clone();
        let kind = self.kind;
        let connection = input
            .connect(
                &port,
                "synctl bridge",
                move |_, bytes, _| {
                    let packet = match kind {
                        DeviceKind::Push => accepted(bytes),
                        DeviceKind::Lc6000 => match bytes {
                            [
                                status @ (0x80 | 0x90 | 0xb0),
                                number @ 0..=127,
                                value @ 0..=127,
                            ] => Some([*status, *number, *value]),
                            _ => None,
                        },
                    };
                    if let Some(bytes) = packet
                        && tx.try_send(bytes).is_err()
                    {
                        callback_overflow.store(true, Ordering::Relaxed);
                    }
                },
                (),
            )
            .map_err(|e| anyhow!(e.to_string()))?;
        if matches!(self.kind, DeviceKind::Lc6000) {
            self.selected_id = Some(port.id());
        }
        self.connected = Some(Connected {
            _connection: connection,
            port,
            rx,
            overflow,
            heartbeat: None,
        });
        self.generation = self.generation.wrapping_add(1);
        self.next_probe = now + Duration::from_secs(1);
        self.retry.reset(now);
        self.last_error = None;
        println!(
            "MIDI connected: {} (generation {})",
            self.name, self.generation
        );
        Ok(())
    }
    pub fn disconnect(&mut self, now: Instant, reason: &str) {
        self.last_error = Some(reason.into());
        if self.connected.take().is_some() {
            self.generation = self.generation.wrapping_add(1);
            eprintln!("MIDI disconnected: {reason}. Waiting to reconnect.");
        }
        self.retry.failed(now);
    }
    /// Returns only events from the current connection. Old queues are destroyed on loss.
    pub fn poll(&mut self, now: Instant) -> Vec<[u8; 3]> {
        crate::midi::poll_platform_events();
        if self.connected.is_none() {
            if self.retry.due(now)
                && let Err(error) = self.connect(now)
            {
                self.last_error = Some(error.to_string());
                eprintln!("MIDI unavailable: {error}; retrying.");
                self.retry.failed(now);
            }
            return vec![];
        }
        if now >= self.next_probe {
            self.next_probe = now + Duration::from_secs(1);
            match self.find() {
                Ok((_, port)) if self.connected.as_ref().is_some_and(|c| c.port == port) => (),
                _ => {
                    self.disconnect(now, "port disappeared or changed");
                    return vec![];
                }
            }
        }
        let connection = self.connected.as_mut().unwrap();
        if connection.overflow.load(Ordering::Relaxed) {
            self.disconnect(now, "input queue overflow");
            return vec![];
        }
        let mut events = vec![];
        for _ in 0..128 {
            match connection.rx.try_recv() {
                Ok([0xfe, _, _]) => connection.heartbeat = Some(now),
                Ok(bytes) => events.push(bytes),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.disconnect(now, "callback channel closed");
                    return vec![];
                }
            }
        }
        if connection
            .heartbeat
            .is_some_and(|time| now.duration_since(time) > Duration::from_secs(2))
        {
            self.disconnect(now, "Active Sensing heartbeat lost");
            return vec![];
        }
        events
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires CoreMIDI; creates only a temporary virtual test source"]
    fn virtual_midi_disconnect_and_reconnect_uses_a_new_generation() {
        use midir::{MidiOutput, os::unix::VirtualOutput};
        let name = format!("synctl recovery test {}", std::process::id());
        let open = || {
            MidiOutput::new("synctl recovery test")
                .unwrap()
                .create_virtual(&name)
                .unwrap()
        };
        let mut output = open();
        let mut link = InputLink::new(&name, Instant::now());
        let deadline = Instant::now() + Duration::from_secs(8);
        while !link.is_connected() && Instant::now() < deadline {
            link.poll(Instant::now());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(link.is_connected());
        let first = link.generation;
        output.send(&[0x90, 92, 127]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(link.poll(Instant::now()), vec![[0x90, 92, 127]]);
        // Queue an old event immediately before removing the source.
        output.send(&[0xb0, 79, 63]).unwrap();
        drop(output);
        std::thread::sleep(Duration::from_millis(1200));
        assert!(link.poll(Instant::now()).is_empty());
        assert!(!link.is_connected());
        let mut output = open();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !link.is_connected() && Instant::now() < deadline {
            assert!(link.poll(Instant::now()).is_empty());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(link.is_connected());
        assert!(link.generation > first);
        output.send(&[0x90, 93, 127]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(link.poll(Instant::now()), vec![[0x90, 93, 127]]);
    }
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "subprocess helper for external MIDI discovery test"]
    fn external_source_helper() {
        use midir::{MidiOutput, os::unix::VirtualOutput};
        let Ok(name) = std::env::var("SYNCTL_TEST_SOURCE") else {
            return;
        };
        let mut output = MidiOutput::new("synctl external test")
            .unwrap()
            .create_virtual(&name)
            .unwrap();
        for _ in 0..100 {
            output.send(&[0xb0, 14, 1]).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires CoreMIDI; discovers a source created by another process"]
    fn discovers_external_source_after_startup() {
        struct Child(std::process::Child);
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let name = format!("synctl external source {}", std::process::id());
        let mut link = InputLink::new(&name, Instant::now());
        assert!(link.poll(Instant::now()).is_empty());
        assert!(!link.is_connected());
        let mut child = Child(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "input_link::tests::external_source_helper",
                    "--nocapture",
                ])
                .env("SYNCTL_TEST_SOURCE", &name)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut received = false;
        while Instant::now() < deadline {
            if link.poll(Instant::now()).contains(&[0xb0, 14, 1]) {
                received = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            received,
            "Long-running process did not discover the external MIDI source"
        );
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while link.is_connected() && Instant::now() < deadline {
            link.poll(Instant::now());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !link.is_connected(),
            "Removed external source was not detected"
        );
    }
    #[test]
    fn input_filter_preserves_mappings_and_excludes_other_channels() {
        assert_eq!(accepted(&[0xfe]), Some([0xfe, 0, 0]));
        assert_eq!(accepted(&[0x90, 92, 127]), Some([0x90, 92, 127]));
        for cc in [3, 9, 14, 20, 27, 71, 79] {
            assert!(accepted(&[0xb0, cc, 127]).is_some());
        }
        for bytes in [
            &[0xb8, 14, 1][..],
            &[0x90, 92, 255],
            &[0x90, 92],
            &[0xb0, 80, 1],
        ] {
            assert!(accepted(bytes).is_none());
        }
    }
}
