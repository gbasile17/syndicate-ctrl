//! Declarative MIDI discovery. Protocol filters belong to drivers, not the transport.
#[derive(Clone, Debug)]
pub enum PortMatch {
    Exact(String),
    /// Case-insensitive substring match, for devices whose OS port names vary.
    /// Module API: available to controller modules even if no built-in module uses it.
    #[allow(dead_code)]
    Contains(String),
}
impl PortMatch {
    pub fn matches(&self, name: &str) -> bool {
        match self {
            Self::Exact(v) => name == v,
            Self::Contains(v) => name.to_uppercase().contains(&v.to_uppercase()),
        }
    }
    pub fn label(&self) -> &str {
        match self {
            Self::Exact(v) | Self::Contains(v) => v,
        }
    }
}
#[derive(Clone)]
pub struct InputProfile {
    pub ports: PortMatch,
    pub decode: fn(&[u8]) -> Option<[u8; 3]>,
    /// Select a deterministic free endpoint and retain its ID across reconnects.
    /// False rejects ambiguous names rather than choosing arbitrarily.
    pub bind_first: bool,
}
pub fn channel_one(bytes: &[u8]) -> Option<[u8; 3]> {
    match bytes {
        [s @ (0x80 | 0x90 | 0xb0), n @ 0..=127, v @ 0..=127] => Some([*s, *n, *v]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_and_case_insensitive_contains_matching() {
        assert!(PortMatch::Exact("Pad".into()).matches("Pad"));
        assert!(!PortMatch::Exact("Pad".into()).matches("Pad 2"));
        let m = PortMatch::Contains("controller".into());
        assert!(m.matches("Vendor CONTROLLER #2"));
        assert!(!m.matches("Vendor display"));
        assert_eq!(m.label(), "controller");
    }
}
