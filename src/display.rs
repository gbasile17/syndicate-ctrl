use crate::{config::Config, feedback::State, midi, osc, pad_leds::PadLeds};
use anyhow::{Context, Result, bail};
use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_6X10},
    pixelcolor::{Bgr565, IntoStorage},
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle},
    text::Text,
};
use rusb::{DeviceHandle, GlobalContext};
use std::{
    convert::Infallible,
    io::ErrorKind,
    net::UdpSocket,
    sync::{atomic::AtomicBool, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const WIDTH: usize = 960;
const HEIGHT: usize = 160;
const STRIDE: usize = 2048;
const MASK: [u8; 4] = [0xe7, 0xf3, 0xe7, 0xff];
const HEADER: [u8; 16] = [0xff, 0xcc, 0xaa, 0x88, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

struct Frame {
    pixels: Vec<u16>,
}
impl Frame {
    fn new() -> Self {
        Self {
            pixels: vec![0; WIDTH * HEIGHT],
        }
    }
    fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![0; STRIDE * HEIGHT];
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let offset = y * STRIDE + x * 2;
                bytes[offset..offset + 2]
                    .copy_from_slice(&self.pixels[y * WIDTH + x].to_le_bytes());
            }
        }
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte ^= MASK[index % 4];
        }
        bytes
    }
}
impl OriginDimensions for Frame {
    fn size(&self) -> Size {
        Size::new(WIDTH as u32, HEIGHT as u32)
    }
}
impl DrawTarget for Frame {
    type Color = Bgr565;
    type Error = Infallible;
    fn draw_iter<I: IntoIterator<Item = Pixel<Bgr565>>>(
        &mut self,
        pixels: I,
    ) -> Result<(), Infallible> {
        for Pixel(point, color) in pixels {
            if (0..WIDTH as i32).contains(&point.x) && (0..HEIGHT as i32).contains(&point.y) {
                self.pixels[point.y as usize * WIDTH + point.x as usize] = color.into_storage();
            }
        }
        Ok(())
    }
}
fn text(frame: &mut Frame, x: i32, y: i32, value: &str, color: Bgr565) {
    let safe: String = value
        .chars()
        .take(36)
        .map(|c| {
            if c.is_ascii() && !c.is_control() {
                c
            } else {
                '?'
            }
        })
        .collect();
    Text::new(
        &safe,
        Point::new(x, y),
        MonoTextStyle::new(&FONT_6X10, color),
    )
    .draw(frame)
    .unwrap();
}
fn render(state: &State) -> Frame {
    let mut frame = Frame::new();
    let white = Bgr565::WHITE;
    let gray = Bgr565::new(12, 24, 12);
    for (index, deck) in state.decks.iter().enumerate() {
        let x = index as i32 * 240 + 10;
        text(&mut frame, x, 15, &format!("DECK {}", index + 1), white);
        if index == 0 {
            let pane = match state.browser_pane {
                Some(crate::browser::Pane::Playlists) => "BROWSE: LISTS",
                Some(crate::browser::Pane::Tracks) => "BROWSE: TRACKS",
                None => "BROWSE: --",
            };
            text(&mut frame, x + 85, 15, pane, gray);
        }
        if index == 3 {
            let bpm = state
                .master_bpm
                .map_or("--".into(), |value| format!("{value:.1}"));
            text(&mut frame, x + 85, 15, &format!("MASTER {bpm}"), gray);
        }
        text(
            &mut frame,
            x,
            35,
            if deck.title.is_empty() {
                "Waiting for track feedback"
            } else {
                &deck.title
            },
            white,
        );
        let artist: String = deck.artist.chars().take(17).collect();
        text(&mut frame, x, 50, &artist, gray);
        let volume = state.volumes[index].map_or("VOL --".into(), |value| {
            format!("VOL {:.1}dB", value * 60.0 - 60.0)
        });
        text(&mut frame, x + 114, 50, &volume, white);
        text(
            &mut frame,
            x,
            70,
            &format!(
                "BPM {}  KEY {}",
                deck.bpm.map_or("--".into(), |v| format!("{v:.1}")),
                deck.key
            ),
            white,
        );
        let status = match (deck.loaded, deck.play_pending, deck.playing) {
            (Some(false), _, _) => "EMPTY",
            (_, Some(true), _) => "START PENDING",
            (_, _, Some(true)) => "PLAYING",
            (_, _, Some(false)) => "STOPPED",
            _ => "STATE UNKNOWN",
        };
        text(&mut frame, x, 90, status, white);
        let loop_label = match deck.loop_active {
            Some(true) => "LOOP ON",
            Some(false) => "LOOP OFF",
            None => "LOOP --",
        };
        text(
            &mut frame,
            x,
            102,
            &format!(
                "{}  SYNC {}",
                loop_label,
                match deck.synced {
                    Some(true) => "ON",
                    Some(false) => "OFF",
                    None => "--",
                }
            ),
            gray,
        );
        Rectangle::new(Point::new(x, 110), Size::new(216, 4))
            .into_styled(PrimitiveStyle::with_fill(gray))
            .draw(&mut frame)
            .unwrap();
        if let Some(progress) = deck.progress {
            Rectangle::new(Point::new(x, 110), Size::new((216.0 * progress) as u32, 4))
                .into_styled(PrimitiveStyle::with_fill(white))
                .draw(&mut frame)
                .unwrap();
        }
        text(&mut frame, x + 25, 158, "LOAD", gray);
        let eject_label = if !state.eject_enabled {
            "EJECT --"
        } else {
            match state.eject_hold[index] {
                Some(crate::screen_buttons::HoldStage::Holding) => "HOLD...",
                Some(crate::screen_buttons::HoldStage::Ready) => "RELEASE",
                None => "EJECT",
            }
        };
        text(&mut frame, x + 140, 158, eject_label, gray);
        for cue in 0..8 {
            let slot = deck.cues.map_or(0, |colors| colors[cue]);
            let rgb = if slot == 0 {
                None
            } else {
                state.palette[usize::from(slot - 1)]
            };
            let color = rgb.map_or(gray, |[r, g, b]| Bgr565::new(r >> 3, g >> 2, b >> 3));
            Rectangle::new(Point::new(x + cue as i32 * 27, 123), Size::new(22, 5))
                .into_styled(PrimitiveStyle::with_fill(color))
                .draw(&mut frame)
                .unwrap();
            text(
                &mut frame,
                x + cue as i32 * 27 + 7,
                145,
                &(cue + 1).to_string(),
                color,
            );
        }
    }
    frame
}

struct Display {
    handle: DeviceHandle<GlobalContext>,
}
impl Display {
    fn open() -> Result<Self> {
        let handle = rusb::open_device_with_vid_pid(0x2982, 0x1967).context(
            "Cannot open Push 2 USB display. Close competing applications and check USB.",
        )?;
        handle
            .claim_interface(0)
            .context("Cannot claim Push 2 display interface 0")?;
        Ok(Self { handle })
    }
    fn flush(&self, frame: &Frame) -> Result<()> {
        let bytes = frame.encode();
        for data in [&HEADER[..], &bytes] {
            let written = self
                .handle
                .write_bulk(0x01, data, Duration::from_secs(1))
                .context("Push 2 display USB write failed")?;
            if written != data.len() {
                bail!("Incomplete Push 2 USB write: {written}/{}", data.len());
            }
        }
        Ok(())
    }
}
impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(0);
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub state: State,
    pub input_generation: u64,
}

/// USB and LED failures retry independently on this worker. Input never waits for USB.
/// A bounded snapshot channel cannot accumulate obsolete frames during an outage.
pub fn spawn_worker(
    led_port: String,
    status: crate::status::Status,
) -> Result<(mpsc::SyncSender<Snapshot>, JoinHandle<Result<()>>)> {
    let (tx, rx) = mpsc::sync_channel::<Snapshot>(1);
    let worker = thread::Builder::new()
        .name("synctl-presentation".into())
        .spawn(move || -> Result<()> {
            let now = Instant::now();
            let mut display = crate::recovery::Output::new("Push display", now);
            let mut leds = crate::recovery::Output::new("Push LEDs", now);
            let mut snapshot = Snapshot::default();
            let mut frame = render(&snapshot.state);
            let mut last_flush = now - Duration::from_secs(1);
            loop {
                let start = Instant::now();
                midi::poll_platform_events();
                let mut dirty = false;
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(next) => {
                        if next.input_generation != snapshot.input_generation {
                            // Force full palette/LED initialization even if a recycled MIDI handle
                            // appears valid after a power cycle.
                            display.reset(start);
                            leds.reset(start);
                        }
                        dirty = next.state != snapshot.state;
                        snapshot = next;
                        if dirty {
                            frame = render(&snapshot.state);
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                }
                leds.tick(
                    start,
                    || PadLeds::open(&led_port),
                    |leds, _| leds.update(&snapshot.state),
                );
                display.tick(start, Display::open, |display, opened| {
                    if opened || dirty || last_flush.elapsed() >= Duration::from_secs(1) {
                        display.flush(&frame)?;
                        last_flush = Instant::now();
                    }
                    Ok(())
                });
                status.component(
                    "display",
                    if display.get().is_some() {
                        "online"
                    } else {
                        "waiting"
                    },
                    display.problem().unwrap_or(if display.get().is_some() {
                        "USB frames active"
                    } else {
                        "Waiting to reopen USB"
                    }),
                );
                status.component(
                    "leds",
                    if leds.get().is_some() {
                        "online"
                    } else {
                        "waiting"
                    },
                    leds.problem().unwrap_or(if leds.get().is_some() {
                        "Palette and LED output active"
                    } else {
                        "Waiting for MIDI output"
                    }),
                );
                thread::sleep(Duration::from_millis(50).saturating_sub(start.elapsed()));
            }
            if let Some(display) = display.get() {
                let _ = display.flush(&Frame::new());
            }
            Ok(())
        })?;
    Ok((tx, worker))
}

/// Dedicated presentation process. It never runs MIDI input processing.
pub fn run(
    config: &Config,
    led_port: Option<&str>,
    seconds: u64,
    running: &AtomicBool,
) -> Result<()> {
    let socket = UdpSocket::bind(config.feedback_bind)
        .context("Cannot bind feedback port. Stop `listen` or another display process.")?;
    socket.set_nonblocking(true)?;
    let display = Display::open()?;
    let mut leds = led_port.map(PadLeds::open).transpose()?;
    let mut state = State::default();
    let mut previous = None;
    let mut frame = render(&state);
    let mut last_flush = Instant::now() - Duration::from_secs(1);
    let start = Instant::now();
    let mut buffer = [0; 65535];
    println!(
        "Display active; feedback at {}. Ctrl-C stops.",
        config.feedback_bind
    );
    println!(
        "Enable Item Info, Playing, PlayPending, BPM, Progress, Cues, CuePress and CuePass in OSC FEEDBACK."
    );
    osc::send(config, &config.address("Feedback/Resend"), 1)?;
    let result = (|| -> Result<()> {
        while midi::active(start, seconds, running) {
            let tick = Instant::now();
            // Bound work per frame even if the receiver is flooded.
            for _ in 0..128 {
                match socket.recv_from(&mut buffer) {
                    Ok((len, _)) => {
                        if let Ok(([], packet)) = rosc::decoder::decode_udp(&buffer[..len]) {
                            state.apply_packet(&packet, &config.address_root);
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error.into()),
                }
            }
            let dirty = previous.as_ref() != Some(&state);
            if dirty {
                frame = render(&state);
                previous = Some(state.clone());
            }
            if let Some(leds) = &mut leds {
                leds.update(&state)?;
            }
            // Push 2 blanks after two seconds without a frame, even for static content.
            if dirty || last_flush.elapsed() >= Duration::from_secs(1) {
                display.flush(&frame)?;
                last_flush = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(50).saturating_sub(tick.elapsed()));
        }
        Ok(())
    })();
    println!(
        "Feedback received: {}/8 palette colors, {}/4 deck cue maps.",
        state.palette.iter().flatten().count(),
        state
            .decks
            .iter()
            .filter(|deck| deck.cues.is_some())
            .count()
    );
    // Clear the display on an orderly exit; LEDs are cleared by their owner.
    let cleared = display.flush(&Frame::new());
    result.and(cleared)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_encoding_uses_bgr_little_endian_and_line_padding() {
        let mut frame = Frame::new();
        frame
            .draw_iter([
                Pixel(Point::new(0, 0), Bgr565::RED),
                Pixel(Point::new(0, 1), Bgr565::BLUE),
            ])
            .unwrap();
        let bytes = frame.encode();
        assert_eq!(bytes.len(), 327680);
        assert_eq!([bytes[0] ^ MASK[0], bytes[1] ^ MASK[1]], [31, 0]);
        assert_eq!(
            [bytes[STRIDE] ^ MASK[0], bytes[STRIDE + 1] ^ MASK[1]],
            [0, 248]
        );
        assert_eq!(bytes[1920] ^ MASK[0], 0);
    }
    #[test]
    fn drawing_clips_and_unknown_state_renders() {
        let mut frame = Frame::new();
        frame
            .draw_iter([
                Pixel(Point::new(-1, 0), Bgr565::WHITE),
                Pixel(Point::new(960, 160), Bgr565::WHITE),
            ])
            .unwrap();
        assert!(frame.pixels.iter().all(|p| *p == 0));
        assert!(render(&State::default()).pixels.iter().any(|p| *p != 0));
    }
}
