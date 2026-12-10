use anyhow::{Context, Result};
use serde::Deserialize;
use std::{net::SocketAddr, path::Path};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub command_destination: SocketAddr,
    pub feedback_bind: SocketAddr,
    #[serde(default = "default_root")]
    pub address_root: String,
    /// Full verified OSC eject paths for decks 1–4. None keeps eject disabled.
    pub eject_addresses: Option<[String; 4]>,
    #[serde(default)]
    pub eject_midi: bool,
    #[serde(default = "default_bpm_step")]
    pub master_bpm_step: f32,
    #[serde(default = "default_volume_step")]
    pub volume_step: f32,
    #[serde(default = "default_lc6000")]
    pub lc6000: Vec<Lc6000Config>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lc6000Config {
    pub initial_deck: usize,
    pub input_id: Option<String>,
    pub output_id: Option<String>,
}
pub fn default_lc6000() -> Vec<Lc6000Config> {
    (1..=2)
        .map(|initial_deck| Lc6000Config {
            initial_deck,
            input_id: None,
            output_id: None,
        })
        .collect()
}

fn default_volume_step() -> f32 {
    0.005
}

fn default_bpm_step() -> f32 {
    0.1
}

fn default_root() -> String {
    "/AutoPilot".into()
}

impl Config {
    pub fn address(&self, suffix: &str) -> String {
        format!("{}/{}", self.address_root, suffix.trim_start_matches('/'))
    }
}

pub fn load(path: &Path) -> Result<Config> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("Cannot read {}", path.display()))?;
    let config: Config = toml::from_str(&text)
        .with_context(|| format!("Invalid configuration: {}", path.display()))?;
    anyhow::ensure!(
        config.address_root.starts_with('/')
            && config.address_root.len() > 1
            && !config.address_root.ends_with('/')
            && !config
                .address_root
                .chars()
                .any(|c| c.is_whitespace() || c == '\0' || "*?[]{},".contains(c)),
        "address_root must be a literal OSC path without a trailing slash"
    );
    anyhow::ensure!(
        config.master_bpm_step.is_finite() && (0.01..=10.0).contains(&config.master_bpm_step),
        "master_bpm_step must be between 0.01 and 10 BPM"
    );
    anyhow::ensure!(
        config.volume_step.is_finite() && (0.001..=0.1).contains(&config.volume_step),
        "volume_step must be between 0.001 and 0.1 of the normalized fader range"
    );
    anyhow::ensure!(
        config.lc6000.len() <= 2
            && config
                .lc6000
                .iter()
                .all(|c| (1..=4).contains(&c.initial_deck)),
        "lc6000 supports at most two controllers with initial_deck 1–4"
    );
    if config.lc6000.len() == 2 {
        let a = &config.lc6000[0];
        let b = &config.lc6000[1];
        anyhow::ensure!(
            a.input_id.is_none() || a.input_id != b.input_id,
            "LC6000 input IDs must be distinct"
        );
        anyhow::ensure!(
            a.output_id.is_none() || a.output_id != b.output_id,
            "LC6000 output IDs must be distinct"
        );
    }
    if let Some(addresses) = &config.eject_addresses {
        anyhow::ensure!(
            addresses.iter().all(|address| address.starts_with('/')
                && address.len() > 1
                && !address
                    .chars()
                    .any(|c| c.is_whitespace() || c == '\0' || "*?[]{} ,".contains(c))),
            "eject_addresses must contain four literal OSC paths"
        );
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_config_is_valid() {
        let config: Config = toml::from_str(include_str!("../config/default.toml")).unwrap();
        assert_eq!(config.command_destination.port(), 9090);
        assert_eq!(config.feedback_bind.port(), 9096);
    }
    #[test]
    fn rejects_unknown_fields() {
        assert!(
            toml::from_str::<Config>(&format!(
                "{}\ntypo = 1",
                include_str!("../config/default.toml")
            ))
            .is_err()
        );
    }
}
