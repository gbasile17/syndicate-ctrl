mod bridge;
mod browser;
mod config;
mod controller;
mod deck_tempo;
mod display;
mod eject_midi;
mod feedback;
mod input_link;
mod lc6000;
mod lc6000_link;
mod midi;
mod osc;
mod pad_leds;
mod recovery;
mod screen_buttons;
mod status;
mod tempo;
mod volume;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Parser)]
#[command(
    version,
    about = "Syndicate controller bridge and hardware diagnostics"
)]
struct Cli {
    #[arg(long, default_value = "config/default.toml")]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List MIDI inputs and outputs. Does not write to hardware.
    Ports,
    /// Show the four-deck dashboard from OSC feedback. Requests a state resend.
    Display {
        /// Also synchronize hot cue pad LEDs on this exact MIDI output.
        #[arg(long)]
        led_port: Option<String>,
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Run live pad control, feedback, display and LEDs together.
    Run {
        #[arg(long, default_value = "Ableton Push 2 Live Port")]
        port: String,
        #[arg(long, default_value = "Ableton Push 2 Live Port")]
        output_port: String,
        /// Read-only localhost status port; 0 disables the UI.
        #[arg(long, default_value_t = 9097)]
        status_port: u16,
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Map hot cues and performance rows. Dry-run unless --live is supplied.
    Bridge {
        #[arg(long)]
        port: String,
        /// Send OSC commands. This can change playback and create hot cues.
        #[arg(long)]
        live: bool,
        /// Read-only localhost status port; 0 disables the UI.
        #[arg(long, default_value_t = 9097)]
        status_port: u16,
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Log incoming MIDI. Does not send OSC or change LEDs.
    Monitor {
        /// Exact MIDI input name from `ports`.
        #[arg(long)]
        port: String,
        /// Stop after this many seconds; zero means until Ctrl-C.
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Light one pad briefly, then turn it off (does not restore its old color).
    Led {
        #[arg(long)]
        port: String,
        #[arg(long, default_value_t = 36, value_parser = clap::value_parser!(u8).range(36..=99))]
        note: u8,
        #[arg(long, default_value_t = 127, value_parser = clap::value_parser!(u8).range(0..=127))]
        color: u8,
    },
    /// Receive and print OSC packets. Does not establish feedback subscriptions.
    Listen {
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Send one integer OSC command. This can change AUTO/PILOT playback.
    Send {
        /// Full OSC address, such as /AutoPilot/Feedback/Resend.
        address: String,
        #[arg(default_value_t = 1, allow_hyphen_values = true)]
        value: i32,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let running = Arc::new(AtomicBool::new(true));
    let flag = running.clone();
    ctrlc::set_handler(move || flag.store(false, Ordering::Relaxed))?;
    match cli.command {
        Command::Ports => midi::ports(),
        Command::Display { led_port, seconds } => display::run(
            &config::load(&cli.config)?,
            led_port.as_deref(),
            seconds,
            &running,
        ),
        Command::Run {
            port,
            output_port,
            status_port,
            seconds,
        } => bridge::run(
            &config::load(&cli.config)?,
            &port,
            true,
            seconds,
            &running,
            Some(&output_port),
            status_port,
        ),
        Command::Bridge {
            port,
            live,
            status_port,
            seconds,
        } => bridge::run(
            &config::load(&cli.config)?,
            &port,
            live,
            seconds,
            &running,
            None,
            status_port,
        ),
        Command::Monitor { port, seconds } => midi::monitor(&port, seconds, &running),
        Command::Led { port, note, color } => midi::led(&port, note, color, &running),
        Command::Listen { seconds } => osc::listen(&config::load(&cli.config)?, seconds, &running),
        Command::Send { address, value } => osc::send(&config::load(&cli.config)?, &address, value),
    }
}
