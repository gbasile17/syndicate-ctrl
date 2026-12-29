use crate::{config::Config, midi::active};
use anyhow::{Context, Result, bail};
use rosc::{OscMessage, OscPacket, OscType};
use std::{
    io::ErrorKind,
    net::UdpSocket,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

fn encode(address: &str, value: i32) -> Result<Vec<u8>> {
    if !address.starts_with('/') || address.chars().any(|c| c.is_whitespace() || c == '\0') {
        bail!("OSC address must start with / and contain no whitespace or NUL");
    }
    Ok(rosc::encoder::encode(&OscPacket::Message(OscMessage {
        addr: address.into(),
        args: vec![OscType::Int(value)],
    }))?)
}

pub fn send(config: &Config, address: &str, value: i32) -> Result<()> {
    let bytes = encode(address, value)?;
    let socket = UdpSocket::bind(if config.command_destination.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })?;
    socket.send_to(&bytes, config.command_destination)?;
    println!(
        "Sent {address} {value} to {}. UDP delivery is not confirmed.",
        config.command_destination
    );
    Ok(())
}

pub fn listen(config: &Config, seconds: u64, running: &AtomicBool) -> Result<()> {
    let socket =
        UdpSocket::bind(config.feedback_bind).context("Cannot bind OSC feedback socket")?;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    println!(
        "Listening on {}. Configure AUTO/PILOT feedback to this address.",
        config.feedback_bind
    );
    let mut buffer = [0; 65535];
    let start = Instant::now();
    while active(start, seconds, running) {
        match socket.recv_from(&mut buffer) {
            Ok((len, peer)) => match rosc::decoder::decode_udp(&buffer[..len]) {
                Ok(([], packet)) => println!("{peer}: {packet:?}"),
                Ok(_) => eprintln!("Ignored OSC datagram with trailing data from {peer}"),
                Err(error) => eprintln!("Invalid OSC from {peer}: {error}"),
            },
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_round_trip() {
        let bytes = encode("/AutoPilot/Deck/1/PlayPause", 1).unwrap();
        let (rest, packet) = rosc::decoder::decode_udp(&bytes).unwrap();
        assert!(rest.is_empty());
        assert_eq!(
            packet,
            OscPacket::Message(OscMessage {
                addr: "/AutoPilot/Deck/1/PlayPause".into(),
                args: vec![OscType::Int(1)]
            })
        );
    }
    #[test]
    fn invalid_addresses() {
        for addr in ["", "bad", "/bad address", "/bad\0"] {
            assert!(encode(addr, 1).is_err());
        }
    }
    #[test]
    fn udp_delivery() {
        let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let config = Config {
            command_destination: receiver.local_addr().unwrap(),
            feedback_bind: "127.0.0.1:0".parse().unwrap(),
            address_root: "/AutoPilot".into(),
            eject_addresses: None,
            eject_midi: false,
            master_bpm_step: 0.1,
            volume_step: 0.005,
            controllers: vec![],
            djlink: Default::default(),
        };
        send(&config, "/test", 1).unwrap();
        let mut bytes = [0; 1024];
        let len = receiver.recv(&mut bytes).unwrap();
        assert!(rosc::decoder::decode_udp(&bytes[..len]).is_ok());
    }
}
