use anyhow::{Result, anyhow, bail};
use midir::{Ignore, MidiInput, MidiOutput};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// CoreMIDI endpoint changes from other processes arrive through the creating
/// thread's CFRunLoop. A CLI must service it even without a GUI event loop.
/// A zero-duration pass does not wait for future events.
pub fn poll_platform_events() {
    #[cfg(target_os = "macos")]
    unsafe {
        use core_foundation_sys::runloop::{CFRunLoopRunInMode, kCFRunLoopDefaultMode};
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.0, 0);
    }
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Pad {
        note: u8,
        pressed: bool,
        velocity: u8,
    },
    Control {
        cc: u8,
        value: u8,
    },
    PitchBend(u16),
    Other,
}

pub fn decode(bytes: &[u8]) -> Event {
    if bytes.len() != 3 || bytes[1] > 127 || bytes[2] > 127 {
        return Event::Other;
    }
    match bytes[0] & 0xf0 {
        0x80 | 0x90 if (36..=99).contains(&bytes[1]) => Event::Pad {
            note: bytes[1],
            pressed: bytes[0] & 0xf0 == 0x90 && bytes[2] != 0,
            velocity: bytes[2],
        },
        0xb0 => Event::Control {
            cc: bytes[1],
            value: bytes[2],
        },
        0xe0 => Event::PitchBend(u16::from(bytes[1]) | (u16::from(bytes[2]) << 7)),
        _ => Event::Other,
    }
}

pub fn ports() -> Result<()> {
    let input = MidiInput::new("synctl discovery")?;
    let output = MidiOutput::new("synctl discovery")?;
    println!("MIDI inputs:");
    for port in input.ports() {
        println!("  {}  [id: {}]", input.port_name(&port)?, port.id());
    }
    println!("MIDI outputs:");
    for port in output.ports() {
        println!("  {}  [id: {}]", output.port_name(&port)?, port.id());
    }
    Ok(())
}

pub fn monitor(name: &str, seconds: u64, running: &AtomicBool) -> Result<()> {
    let mut input = MidiInput::new("synctl monitor")?;
    input.ignore(Ignore::None);
    let matches: Vec<_> = input
        .ports()
        .into_iter()
        .filter(|p| input.port_name(p).is_ok_and(|n| n == name))
        .collect();
    if matches.len() != 1 {
        bail!(
            "Expected one input named {name:?}; found {}. Run `ports`.",
            matches.len()
        );
    }
    // The callback only copies bounded messages and never waits on logging or I/O.
    let (tx, rx) = mpsc::sync_channel(1024);
    let dropped = Arc::new(AtomicU64::new(0));
    let callback_dropped = dropped.clone();
    let _connection = input
        .connect(
            &matches[0],
            "synctl monitor",
            move |timestamp, bytes, _| {
                if bytes.len() > 3 {
                    callback_dropped.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let mut data = [0; 3];
                data[..bytes.len()].copy_from_slice(bytes);
                if tx.try_send((timestamp, data, bytes.len())).is_err() {
                    callback_dropped.fetch_add(1, Ordering::Relaxed);
                }
            },
            (),
        )
        .map_err(|e| anyhow!(e.to_string()))?;
    println!("Monitoring {name}. Press pads or turn encoders. Ctrl-C stops.");
    let start = Instant::now();
    while active(start, seconds, running) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((timestamp, data, len)) => println!(
                "{timestamp:>12} us  {:02X?}  {:?}",
                &data[..len],
                decode(&data[..len])
            ),
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("MIDI callback disconnected"),
        }
    }
    println!(
        "Stopped. Dropped/unsupported long messages: {}",
        dropped.load(Ordering::Relaxed)
    );
    Ok(())
}

pub fn active(start: Instant, seconds: u64, running: &AtomicBool) -> bool {
    running.load(Ordering::Relaxed)
        && (seconds == 0 || start.elapsed() < Duration::from_secs(seconds))
}

pub fn led(name: &str, note: u8, color: u8, running: &AtomicBool) -> Result<()> {
    let output = MidiOutput::new("synctl LED test")?;
    let matches: Vec<_> = output
        .ports()
        .into_iter()
        .filter(|p| output.port_name(p).is_ok_and(|n| n == name))
        .collect();
    if matches.len() != 1 {
        bail!(
            "Expected one output named {name:?}; found {}. Run `ports`.",
            matches.len()
        );
    }
    let mut connection = output
        .connect(&matches[0], "synctl LED test")
        .map_err(|e| anyhow!(e.to_string()))?;
    connection.send(&[0x90, note, color])?;
    let start = Instant::now();
    while active(start, 2, running) {
        std::thread::sleep(Duration::from_millis(20));
    }
    connection.send(&[0x90, note, 0])?;
    println!("Sent LED test and off messages for note {note}.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pad_press_and_release() {
        assert_eq!(
            decode(&[0x90, 36, 100]),
            Event::Pad {
                note: 36,
                pressed: true,
                velocity: 100
            }
        );
        for status in [0x80, 0x90] {
            assert_eq!(
                decode(&[status, 99, 0]),
                Event::Pad {
                    note: 99,
                    pressed: false,
                    velocity: 0
                }
            );
        }
        assert_eq!(
            decode(&[0x80, 36, 64]),
            Event::Pad {
                note: 36,
                pressed: false,
                velocity: 64
            }
        );
    }
    #[test]
    fn rejects_short_and_invalid_data() {
        for bytes in [&[][..], &[0x90, 36], &[0x90, 36, 255], &[0x90, 100, 1]] {
            assert_eq!(decode(bytes), Event::Other);
        }
    }
    #[test]
    fn pitch_bend_and_cc() {
        assert_eq!(decode(&[0xe0, 127, 127]), Event::PitchBend(16383));
        assert_eq!(
            decode(&[0xb0, 71, 127]),
            Event::Control { cc: 71, value: 127 }
        );
    }
}
