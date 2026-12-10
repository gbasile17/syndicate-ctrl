use anyhow::{Result, ensure};
use std::time::{Duration, Instant};

pub const PORT_NAME: &str = "synctl Control";
// Stable CoreMIDI ID keeps learned assignments associated with the same source after restart.
#[cfg(target_os = "macos")]
const SOURCE_ID: i32 = 0x50504c54;
const PULSE: Duration = Duration::from_millis(30);

fn message(deck: usize, pressed: bool) -> Result<[u8; 3]> {
    ensure!(deck < 4, "Invalid eject deck index");
    Ok([0xbf, 80 + deck as u8, if pressed { 127 } else { 0 }])
}

#[derive(Default)]
struct Releases([Option<Instant>; 4]);
impl Releases {
    fn due(&self, now: Instant) -> Vec<usize> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(deck, time)| time.filter(|time| now >= *time).map(|_| deck))
            .collect()
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use anyhow::{anyhow, bail};
    use coremidi::{Client, PacketBuffer, Properties, Source, VirtualSource};

    pub struct EjectMidi {
        // Drop the endpoint before its owning client.
        source: VirtualSource,
        _client: Client,
        releases: Releases,
    }
    impl EjectMidi {
        pub fn open() -> Result<Self> {
            if Source::from_unique_id(SOURCE_ID as u32).is_some()
                || Source::from_name(PORT_NAME).is_some()
            {
                bail!(
                    "synctl Control endpoint ID is already in use; stop the other bridge process first"
                );
            }
            let client = Client::new("synctl Control")
                .map_err(|code| anyhow!("CoreMIDI client error: {code}"))?;
            let source = client
                .virtual_source(PORT_NAME)
                .map_err(|code| anyhow!("CoreMIDI source error: {code}"))?;
            source
                .set_property(&Properties::unique_id(), SOURCE_ID)
                .map_err(|code| anyhow!("Cannot set stable MIDI source ID: {code}"))?;
            Ok(Self {
                source,
                _client: client,
                releases: Releases::default(),
            })
        }
        fn send(&self, deck: usize, pressed: bool) -> Result<()> {
            let packets = PacketBuffer::new(0, &message(deck, pressed)?);
            self.source
                .received(&packets)
                .map_err(|code| anyhow!("CoreMIDI send error: {code}"))
        }
        pub fn fire(&mut self, deck: usize, now: Instant) -> Result<()> {
            ensure!(deck < 4, "Invalid eject deck index");
            if self.releases.0[deck].is_some() {
                self.send(deck, false)?;
            }
            self.send(deck, true)?;
            self.releases.0[deck] = Some(now + PULSE);
            Ok(())
        }
        pub fn poll(&mut self, now: Instant) -> Result<()> {
            for deck in self.releases.due(now) {
                self.send(deck, false)?;
                self.releases.0[deck] = None;
            }
            Ok(())
        }
    }
    impl Drop for EjectMidi {
        fn drop(&mut self) {
            for deck in 0..4 {
                if self.releases.0[deck].is_some() {
                    let _ = self.send(deck, false);
                }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::*;
    pub struct EjectMidi;
    impl EjectMidi {
        pub fn open() -> Result<Self> {
            anyhow::bail!("Virtual eject MIDI is currently supported only on macOS")
        }
        pub fn fire(&mut self, _: usize, _: Instant) -> Result<()> {
            anyhow::bail!("Virtual MIDI unavailable")
        }
        pub fn poll(&mut self, _: Instant) -> Result<()> {
            Ok(())
        }
    }
}
pub use platform::EjectMidi;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_deck_has_a_distinct_channel_16_cc() {
        for deck in 0..4 {
            assert_eq!(message(deck, true).unwrap(), [0xbf, 80 + deck as u8, 127]);
            assert_eq!(message(deck, false).unwrap(), [0xbf, 80 + deck as u8, 0]);
        }
        assert!(message(4, true).is_err());
    }
    #[test]
    fn release_deadline_does_not_block_the_control_loop() {
        let now = Instant::now();
        let mut releases = Releases::default();
        releases.0[2] = Some(now + PULSE);
        assert!(releases.due(now).is_empty());
        assert_eq!(releases.due(now + PULSE), vec![2]);
        releases.0[2] = None;
        assert!(releases.due(now + PULSE).is_empty());
    }
}
