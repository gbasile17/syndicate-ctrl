//! The only device registration table. New modules do not edit bridge.rs or MIDI transport.
use super::Registration;
use crate::config::{Config, ControllerConfig};
use anyhow::{Result, ensure};
type Factory = fn(usize, &ControllerConfig) -> Result<Registration>;
const MODULES: &[(&str, Factory)] = &[("simple-midi", super::simple_midi::register)];
/// Preserve the existing run/bridge CLI while routing its primary input through a module.
pub fn primary(config: &Config, input_port: &str, presentation_port: Option<&str>) -> Registration {
    super::push::register(config, input_port, presentation_port)
}
pub fn build(config: &Config) -> Result<Vec<Registration>> {
    ensure!(
        config.controllers.len() <= 16,
        "Too many configured controllers"
    );
    let mut registrations = vec![];
    for (i, c) in config.controllers.iter().enumerate() {
        let factory = MODULES
            .iter()
            .find(|(name, _)| *name == c.driver)
            .map(|(_, f)| f)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Unknown controller module {:?}; registered modules: {}",
                    c.driver,
                    MODULES
                        .iter()
                        .map(|(n, _)| *n)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        registrations.push(factory(i, c)?);
    }
    for (i, a) in registrations.iter().enumerate() {
        for b in &registrations[i + 1..] {
            ensure!(a.key != b.key, "Duplicate controller status key {}", a.key);
            ensure!(
                a.input_id.is_none() || a.input_id != b.input_id,
                "Duplicate controller input ID"
            );
            ensure!(
                a.output_id.is_none() || a.output_id != b.output_id,
                "Duplicate controller output ID"
            );
        }
    }
    Ok(registrations)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> Config {
        toml::from_str(include_str!("../../config/default.toml")).unwrap()
    }
    #[test]
    fn default_has_no_optional_modules_and_opt_in_module_is_registered() {
        let mut config = config();
        assert!(build(&config).unwrap().is_empty());
        let module: ControllerConfig =
            toml::from_str("driver='simple-midi'\ninput_name='Test keys'\ninitial_deck=3").unwrap();
        config.controllers.push(module);
        let registrations = build(&config).unwrap();
        assert_eq!(registrations.len(), 1);
        assert!(registrations[0].driver.detail().contains("Deck 3"));
        config.controllers[0].driver = "typo".into();
        assert!(build(&config).is_err());
    }
    #[test]
    fn invalid_module_options_and_duplicate_id_are_errors() {
        let mut config = config();
        let module = |id: &str| -> ControllerConfig {
            toml::from_str(&format!(
                "driver='simple-midi'\ninput_name='Test'\ninput_id='{id}'"
            ))
            .unwrap()
        };
        config.controllers = vec![module("42"), module("42")];
        assert!(build(&config).is_err());
        config.controllers.clear();
        config.controllers.push(
            toml::from_str("driver='simple-midi'\ninput_name='Test'\n[options]\nwrong_option=4")
                .unwrap(),
        );
        assert!(build(&config).is_err());
    }
}
